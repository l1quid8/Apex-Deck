//! Real, independently reopened Host stores; no live provider or listener.
//! Work is driven by the home service, never by a test calling individual
//! transfer, inference or status steps after the initial handoffs.
use super::*;
use apex_host::{
    one_alfred::handoff::{catchup_page, HomeChat},
    personal_worker::{ReasonOut, WorkerTools},
    test_support::seed_alfred_status_thread,
};
use apex_provenance::alfred_membership::roster::Target;
use service::Event;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{mpsc, watch, Notify};

const THREAD: &str = "only-on-pc";
const QUESTION: &str = "Can you still remember?";
const ANSWER: &str = "An answer with a private fact";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Case {
    Forget,
    InFlight,
    Stop,
    Abort,
    LostResponse,
    Stale,
    Remove,
    SmallerBudget,
    SlowStatus,
}

#[tokio::test]
async fn a_stalled_status_proof_cannot_block_initial_catchup_or_an_ordinary_reply() {
    timeout(WAIT * 10, exercise(Case::SlowStatus))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_lost_provider_response_stops_the_pass_and_only_the_next_question_runs_on_reopen() {
    timeout(WAIT * 10, exercise(Case::LostResponse))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn aborting_the_service_releases_the_claim_without_restarting_the_host() {
    timeout(WAIT * 10, exercise(Case::Abort))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn an_old_wake_blocked_on_the_journal_cannot_spend_after_a_failed_new_wake() {
    timeout(WAIT * 10, exercise(Case::Stale))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn completion_during_a_new_transfer_cannot_publish_old_memory() {
    timeout(WAIT * 10, exercise(Case::InFlight))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn withdrawal_and_status_advance_while_a_reply_waits_then_replay_displays_nothing() {
    timeout(WAIT * 10, exercise(Case::Forget))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn shutdown_retires_only_the_held_claim_and_reopen_never_repeats_it() {
    timeout(WAIT * 10, exercise(Case::Stop))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn removal_during_a_held_reply_stops_publication_to_all_readers() {
    timeout(WAIT * 10, exercise(Case::Remove))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn shrinking_the_context_does_not_block_a_later_short_question() {
    timeout(WAIT * 10, exercise(Case::SmallerBudget))
        .await
        .unwrap()
        .unwrap();
}

async fn exercise(case: Case) -> Result<(), String> {
    let (mac, pc, server, mobile) = tokio::join!(endpoint(), endpoint(), endpoint(), endpoint());
    let (main, a, b, link_a, link_b) = (new_key()?, new_key()?, new_key()?, new_key()?, new_key()?);
    let roots = Roots {
        alfred: [3; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&main),
        phone_endpoint: *mobile.id().as_bytes(),
    };
    let phone = Installation {
        uid: 1,
        folder: "/phone",
        roots,
        site: Site::Phone,
        signer: &main,
    };
    let author = Installation {
        folder: "/mac",
        site: Site::Computer(Computer {
            endpoint: *mac.id().as_bytes(),
            service: signing_identity(&a),
            link: signing_identity(&link_a),
        }),
        signer: &a,
        ..phone
    };
    let worker = Installation {
        folder: "/pc",
        site: Site::Computer(Computer {
            endpoint: *pc.id().as_bytes(),
            service: signing_identity(&b),
            link: signing_identity(&link_b),
        }),
        signer: &b,
        ..phone
    };
    let from_mac = Installation {
        signer: &link_a,
        ..author
    };
    let from_pc = Installation {
        signer: &link_b,
        ..worker
    };
    let (one, mut source, mut home, mut reader) = joined(author, phone);
    let (two, target) = join_computer(
        worker,
        phone,
        &mut home,
        &mut reader,
        Some((author, &mut source)),
    );
    let (mac_disk, pc_disk, home_disk, phone_disk) = (
        Saved::new(source),
        Saved::new(target),
        Saved::new(home),
        Saved::new(reader),
    );
    let temp =
        Temp(std::env::temp_dir().join(format!("apex-wake-{}", SecretKey::generate().public())));
    let (src, src_id) = temp.machine("mac");
    let (dst, dst_id) = temp.machine("pc");
    let (hub, owner) = temp.machine("home");
    seed_alfred_status_thread(&dst, &dst_id, THREAD)?;
    let fact = src
        .personal_memory_add(&src_id, MEMORY)?
        .assistant
        .facts
        .last()
        .unwrap()
        .id
        .clone();
    let route = |agreement, service, id: &str| {
        Handoff::new(
            roots.alfred,
            agreement,
            service,
            roots.home,
            id.into(),
            owner.clone(),
            "api.openai.com".into(),
        )
    };
    let path = route(one, signing_identity(&a), &src_id)?;
    let other = route(two, signing_identity(&b), &dst_id)?;
    let local = mac_disk.open(&signing_identity(&a));
    let remote = pc_disk.open(&signing_identity(&b));
    let home = home_disk.open(&roots.home);
    for (computer, host, path, store, service, key) in [
        (&mac, &src, &path, &local, author, from_mac),
        (&pc, &dst, &other, &remote, worker, from_pc),
    ] {
        let sender = Transfer { store, host, path };
        let receiver = Transfer {
            store: &home,
            host: &hub,
            path,
        };
        let (out, incoming) = dial(computer, &server, ALPN).await;
        let (sent, received) = tokio::join!(
            sender.send(out, service, key, NEXT),
            receiver.receive(incoming, 1, "/home", roots, server.secret_key())
        );
        sent?;
        received?;
    }
    // Queue while the data links are offline. Only the local gesture is a fixture.
    local
        .try_lock()
        .unwrap()
        .with_replica(1, "/mac", roots, author.site, |r| {
            let mut send = |text: &str| {
                let doc = path.fixture_message(&src, r.head(), text)?;
                path.queue_message(&src, r, sign(&a, &doc)?)
            };
            if case == Case::SmallerBudget {
                send(&"z".repeat(4100))?;
            }
            send(QUESTION)?;
            if matches!(case, Case::Stop | Case::Abort | Case::LostResponse) {
                send("Next question")?;
            }
            if case == Case::SlowStatus {
                let note = path.fixture_status(&src, r.head(), THREAD)?;
                path.queue_message(&src, r, sign(&a, &note)?)?;
            }
            Ok(())
        })?;
    drop((src, dst, hub, local, remote, home));
    let (src, dst, hub) = (temp.reopen("mac"), temp.reopen("pc"), temp.reopen("home"));
    let local = mac_disk.open(&signing_identity(&a));
    let remote = pc_disk.open(&signing_identity(&b));
    let home = home_disk.open(&roots.home);
    let phone_store = phone_disk.open(&roots.phone);
    let conversation = HomeChat {
        home: &hub,
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    let mut service = service::Home::open(conversation, &owner, server.secret_key(), true)?;
    let src_queue = Transfer {
        host: &src,
        store: &local,
        path: &path,
    };
    let dst_queue = Transfer {
        host: &dst,
        store: &remote,
        path: &other,
    };
    let mut sender = status::Computer::new(&src, &local, &src_id, author, from_mac, true);
    let mut receiver = status::Computer::new(&dst, &remote, &dst_id, worker, from_pc, true);
    let phone_reader = reads::Reader {
        local: phone,
        store: &phone_store,
    };
    let desktop = reads::Reader {
        local: worker,
        store: &remote,
    };
    let (_unused, stale) = dial(&mac, &server, service::ALPN).await;
    let (left, mac_queue) = dial(&mac, &server, service::ALPN).await;
    let (right, pc_queue) = dial(&pc, &server, service::ALPN).await;
    let (mac_agent, mac_work) = dial(&mac, &server, status::ALPN).await;
    let (pc_agent, pc_work) = dial(&pc, &server, status::ALPN).await;
    let (phone_in, phone_out) = dial(&mobile, &server, reads::ALPN).await;
    let (pc_in, pc_out) = dial(&pc, &server, reads::ALPN).await;
    let links = vec![
        stale, mac_queue, pc_queue, mac_work, pc_work, phone_out, pc_out,
    ];
    let (wake, sessions) = watch::channel(links.clone());
    let (tx, mut events) = mpsc::unbounded_channel();
    let (display, mut shown) = mpsc::unbounded_channel();
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let tools = WorkerTools {
        reason: Arc::new({
            let (calls, started, release) = (calls.clone(), started.clone(), release.clone());
            move |_, request, folders| {
                assert_eq!(calls.fetch_add(1, Ordering::SeqCst), 0);
                assert_eq!(request.turns[0].content, QUESTION);
                assert!(request.system.contains(MEMORY));
                assert!(
                    folders.is_empty() && request.computer.is_none() && request.admin.is_none()
                );
                started.notify_one();
                let release = release.clone();
                Box::pin(async move {
                    release.notified().await;
                    if case == Case::LostResponse {
                        return Err("No provider response".into());
                    }
                    Ok(ReasonOut {
                        cost_micros: Some(43),
                        ..ReasonOut::text(ANSWER)
                    })
                })
            }
        }),
        tool: Arc::new(|_| panic!("Unexpected tool")),
        execute: Arc::new(|_, _| panic!("Unexpected command")),
    };
    let held = RefCell::new(None);
    let stalled = Notify::new();
    let keep_alive = (case == Case::Abort).then(|| wake.clone());
    let scenario = async {
        let next = |n| Event::Received(n);
        let routed = || Event::Routing(status::Progress::Idle);
        let count = if matches!(
            case,
            Case::SmallerBudget | Case::Stop | Case::Abort | Case::SlowStatus | Case::LostResponse
        ) {
            2
        } else {
            1
        };
        assert_eq!(events.recv().await.unwrap(), next(count));
        if case == Case::SlowStatus {
            // Keep the proof open. A routing timeout before either
            // publication would surface as an unexpected RoutingFailed.
            stalled.notified().await;
        } else {
            assert_eq!(events.recv().await.unwrap(), routed());
        }
        if case == Case::Stale {
            // The first answer is parked at the journal, with the old
            // snapshot. The next wake cannot establish current membership.
            assert_eq!(events.recv().await.unwrap(), Event::DeliveryFailed);
            wake.send_replace(vec![]);
            assert_eq!(events.recv().await.unwrap(), Event::TransferFailed);
            assert_eq!(events.recv().await.unwrap(), Event::RoutingFailed);
            assert_eq!(events.recv().await.unwrap(), Event::DeliveryFailed);
            drop(held.borrow_mut().take());
            assert_eq!(events.recv().await.unwrap(), Event::Deferred);
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert_eq!(
                hub.personal_get(&owner)?.extra["alfredChatV1"][0]["reply"],
                "Waiting"
            );
            // Idle services hold no maintenance permit. While sealed, even
            // an empty-link wake must refuse routing and publication.
            hub.maintenance
                .try_begin("test".into(), now_ms() + 30_000, now_ms(), || Ok(()))?;
            wake.send_replace(vec![]);
            assert_eq!(events.recv().await.unwrap(), Event::TransferFailed);
            assert_eq!(events.recv().await.unwrap(), Event::RoutingFailed);
            assert_eq!(events.recv().await.unwrap(), Event::DeliveryFailed);
            hub.maintenance.cancel("test")?;
            drop(wake);
            return Ok(());
        }
        started.notified().await;
        assert_eq!(
            events.recv().await.unwrap(),
            Event::Delivered {
                readers: 2,
                rows: 0
            }
        );
        assert!(hub
            .maintenance
            .try_begin("test".into(), now_ms() + 2000, now_ms(), || Ok(()))
            .is_err());
        match case {
            Case::Stale => unreachable!(),
            Case::LostResponse => {
                release.notify_one();
                assert_eq!(events.recv().await.unwrap(), Event::Unconfirmed);
                assert_eq!(
                    events.recv().await.unwrap(),
                    Event::Delivered {
                        readers: 2,
                        rows: 4
                    }
                );
                drop(wake);
                return Ok(());
            }
            Case::Stop | Case::Abort => {
                drop(wake);
                return Ok::<_, String>(());
            }
            Case::Remove => {
                let removal =
                    local
                        .try_lock()
                        .unwrap()
                        .with_replica(1, "/mac", roots, author.site, |r| {
                            r.removal_request(Target::Computer(one), author.signer)
                        })?;
                home.try_lock()
                    .unwrap()
                    .with_replica(1, "/home", roots, Site::Home, |r| r.observe(removal))?;
                release.notify_one();
                assert_eq!(events.recv().await.unwrap(), Event::Unconfirmed);
                assert_eq!(events.recv().await.unwrap(), Event::Deferred);
                assert_eq!(events.recv().await.unwrap(), Event::DeliveryFailed);
                assert!(shown.try_recv().is_err());
                drop(wake);
                return Ok(());
            }
            Case::InFlight => {
                src.personal_memory_forget(&src_id, &fact)?;
                // The new stream cannot answer before this task yields.
                // Finish inference before the withdrawal commits at home.
                wake.send_replace(links.clone());
                release.notify_one();
                assert_eq!(events.recv().await.unwrap(), Event::Unconfirmed);
                assert_eq!(events.recv().await.unwrap(), next(1));
                assert_eq!(events.recv().await.unwrap(), routed());
            }
            Case::Forget => {
                src.personal_memory_forget(&src_id, &fact)?;
                local
                    .try_lock()
                    .unwrap()
                    .with_replica(1, "/mac", roots, author.site, |r| {
                        let note = path.fixture_status(&src, r.head(), THREAD)?;
                        path.queue_message(&src, r, sign(&a, &note)?)
                    })?;
                // The old wake and a repeated new wake must not cancel the
                // active model or leave withdrawal behind the model wait.
                for _ in 0..5 {
                    wake.send_replace(links.clone());
                }
                assert_eq!(events.recv().await.unwrap(), next(2));
                // The initial catch-up may finish before routing. No
                // question is terminal until the computer answers.
                let first = events.recv().await.unwrap();
                let status = if first
                    == (Event::Delivered {
                        readers: 2,
                        rows: 0,
                    }) {
                    events.recv().await.unwrap()
                } else {
                    first
                };
                assert_eq!(status, routed());
                // Both followers see the durable status before the earlier
                // inference is allowed to complete.
                assert_eq!(
                    events.recv().await.unwrap(),
                    Event::Delivered {
                        readers: 2,
                        rows: 4
                    }
                );
                let mut seen = Vec::new();
                for _ in 0..2 {
                    let (device, rows): (&str, Vec<History>) = shown.recv().await.unwrap();
                    assert!(!seen.contains(&device));
                    seen.push(device);
                    assert_eq!(rows.len(), 2);
                    assert!(
                        matches!(&rows[1], History::Quote { text, .. } if text == "The thread is idle.")
                    );
                }
                let history = reads::Home {
                    store: &home,
                    uid: 1,
                    folder: "/home",
                    roots,
                };
                let (out, incoming) = dial(&mobile, &server, reads::ALPN).await;
                let (sent, read) = tokio::join!(
                    history.deliver(incoming, &hub, &owner, 0, 100),
                    phone_reader.receive(out, |rows| {
                        assert!(rows.iter().all(|row| !matches!(row, History::Memory { .. })));
                        assert!(rows.iter().any(|row| matches!(row, History::Quote { text, .. } if text == "The thread is idle.")));
                        Ok(())
                    })
                );
                assert_eq!(sent?, read?);
                release.notify_one();
                assert_eq!(events.recv().await.unwrap(), Event::Unconfirmed);
            }
            Case::SlowStatus | Case::SmallerBudget => {
                release.notify_one();
                assert_eq!(events.recv().await.unwrap(), Event::Answered);
                if case == Case::SmallerBudget {
                    assert_eq!(events.recv().await.unwrap(), Event::Deferred);
                }
            }
        }
        let expected = if case == Case::Forget { 4 } else { 2 };
        assert_eq!(
            events.recv().await.unwrap(),
            Event::Delivered {
                readers: 2,
                rows: expected * 2
            }
        );
        let mut seen = Vec::new();
        for _ in 0..2 {
            let (device, rows): (&str, Vec<History>) = shown.recv().await.unwrap();
            assert!(!seen.contains(&device));
            seen.push(device);
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows.iter()
                    .any(|r| matches!(r, History::Quote { text, .. } if text == ANSWER)),
                matches!(case, Case::SmallerBudget | Case::SlowStatus)
            );
            if matches!(case, Case::Forget | Case::InFlight) {
                assert!(rows
                    .iter()
                    .any(|r| matches!(r, History::Quote { role, .. } if role == "system")));
            }
        }
        if case == Case::SlowStatus {
            drop(wake);
            return Ok(());
        }
        wake.send_replace(links.clone());
        assert_eq!(events.recv().await.unwrap(), next(0));
        assert_eq!(events.recv().await.unwrap(), routed());
        if case == Case::SmallerBudget {
            assert_eq!(events.recv().await.unwrap(), Event::Deferred);
        }
        assert_eq!(
            events.recv().await.unwrap(),
            Event::Delivered {
                readers: 2,
                rows: expected * 2
            }
        );
        assert!(shown.try_recv().is_err());
        drop(wake);
        Ok(())
    };
    let report = |event| {
        if case == Case::Stale && event == Event::Routing(status::Progress::Idle) {
            held.replace(Some(home.try_lock().unwrap()));
        }
        if case == Case::SmallerBudget && event == Event::Received(2) {
            hub.personal_configure(
                &owner,
                serde_json::from_value(json!({"contextBudgetChars":4000})).unwrap(),
            )
            .unwrap();
        }
        tx.send(event).unwrap();
    };
    let home_loop = async {
        if case == Case::Abort {
            tokio::select! {
                res = service.run_fixture(sessions, &tools, report) => panic!("unexpected shutdown {res:?}"),
                res = scenario => return res,
            }
        }
        tokio::try_join!(service.run_fixture(sessions, &tools, report), scenario)?;
        Ok::<_, String>(())
    };
    tokio::select! {
        res = Box::pin(home_loop) => res?,
        res = src_queue.serve_queue(left, author, from_mac) => panic!("Mac queue ended {res:?}"),
        res = dst_queue.serve_queue(right, worker, from_pc) => panic!("PC queue ended {res:?}"),
        res = sender.serve_connection(mac_agent) => panic!("Mac worker ended {res:?}"),
        res = async {
            if case == Case::SlowStatus {
                let _held_proof = pc_agent.accept_bi().await.unwrap();
                stalled.notify_one();
                std::future::pending::<()>().await;
            }
            receiver.serve_connection(pc_agent).await
        } => panic!("PC worker ended {res:?}"),
        res = phone_reader.follow_catchup(phone_in, &owner, |rows| {
            display.send(("phone",rows.to_vec())).unwrap(); Ok(())
        }) => panic!("Phone ended {res:?}"),
        res = desktop.follow_catchup(pc_in, &owner, |rows| {
            display.send(("pc",rows.to_vec())).unwrap(); Ok(())
        }) => panic!("Desktop ended {res:?}"),
    }
    drop(keep_alive);
    drop(held);
    if case == Case::Stale {
        assert!(hub.personal_get(&owner)?.costs.is_empty());
        return Ok(());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(sender.status_reads(), 0);
    assert_eq!(receiver.status_reads(), usize::from(case == Case::Forget));
    let assistant = hub.personal_get(&owner)?;
    assert!(assistant.events.is_empty() && assistant.tasks.is_empty());
    assert_eq!(assistant.costs.len(), 1);
    if matches!(case, Case::Stop | Case::Abort | Case::LostResponse) {
        assert!(assistant.extra["alfredChatV1"][0]["reply"]
            .get("Unknown")
            .is_some());
        assert_eq!(assistant.extra["alfredChatV1"][1]["reply"], "Waiting");
        drop(service);
        drop((hub, home));
        let hub = temp.reopen("home");
        let home = home_disk.open(&roots.home);
        let conversation = HomeChat {
            home: &hub,
            store: &home,
            uid: 1,
            folder: "/home",
            roots,
        };
        let mut service = service::Home::open(conversation, &owner, server.secret_key(), false)?;
        let (wake, sessions) = watch::channel(vec![]);
        let sent = Arc::new(AtomicUsize::new(0));
        let mut next = tools.clone();
        next.reason = Arc::new({
            let sent = sent.clone();
            move |_, request, _| {
                assert_eq!(request.turns[0].content, "Next question");
                assert_eq!(sent.fetch_add(1, Ordering::SeqCst), 0);
                Box::pin(async { Ok(ReasonOut::text("Second answer")) })
            }
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (res, ()) = tokio::join!(
            service.run_fixture(sessions, &next, |e| tx.send(e).unwrap()),
            async {
                assert_eq!(rx.recv().await.unwrap(), Event::Received(0));
                assert_eq!(
                    rx.recv().await.unwrap(),
                    Event::Routing(status::Progress::Idle)
                );
                assert_eq!(rx.recv().await.unwrap(), Event::Answered);
                assert_eq!(
                    rx.recv().await.unwrap(),
                    Event::Delivered {
                        readers: 0,
                        rows: 0
                    }
                );
                drop(wake);
            }
        );
        res?;
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        assert_eq!(catchup_page(&hub, &owner, |_, _| Ok(()))?.quotes.len(), 4);
    }
    Ok(())
}
