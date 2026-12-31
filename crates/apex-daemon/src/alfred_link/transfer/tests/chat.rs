//! A real membership and loopback transports. Only the local Send
//! gesture and inference are fixtures. No provider, renderer or command.
use super::*;
use apex_host::{
    one_alfred::handoff::{exchange_page, HomeChat},
    personal::{CostSource, PersonalAssistantView},
    personal_worker::{ReasonOut, WorkerTools},
};
use apex_provenance::alfred_membership::roster::Target;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

const QUESTION: &str = "yes";
const REPLY: &str = r#"{"reply":"An answer","task":{"argv":["noop"]}}"#;

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    LostReceipt,
    Phone,
    Interrupted,
    InterruptedAfterUsage,
    Forget,
    Remove,
    Reset,
    Budget,
}

async fn conversation(case: Scenario) {
    let (client, server, mobile) = tokio::join!(endpoint(), endpoint(), endpoint());
    let phone_key = new_key().unwrap();
    let service_key = new_key().unwrap();
    let link_key = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&phone_key),
        phone_endpoint: *mobile.id().as_bytes(),
    };
    let device = Computer {
        endpoint: *client.id().as_bytes(),
        service: signing_identity(&service_key),
        link: signing_identity(&link_key),
    };
    let service = Installation {
        uid: 1,
        folder: "/source",
        roots,
        site: Site::Computer(device),
        signer: &service_key,
    };
    let key = Installation {
        signer: &link_key,
        ..service
    };
    let phone = Installation {
        site: Site::Phone,
        folder: "/phone",
        signer: &phone_key,
        ..service
    };
    let (agreement, pc, home, mobile_journal) = joined(service, phone);
    let pc_saved = Saved::new(pc);
    let home_saved = Saved::new(home);
    let temp =
        Temp(std::env::temp_dir().join(format!("apex-chat-{}", SecretKey::generate().public())));
    let (src, id) = temp.machine("source");
    let (dst, target) = temp.machine("home");
    if case == Scenario::Phone {
        // Fill the first page with old, settled chat before handoff.
        for i in 0..100 {
            src.personal_pause(&id, &format!("earlier-{i}"), false)
                .unwrap();
        }
    }
    src.personal_memory_add(&id, MEMORY).unwrap();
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

    // Queue offline. Reopen both journals and both Host instances. A retry
    // cannot depend on a transport, in-memory session, or newly minted ID.
    let queued = {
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
        let message = pc
            .try_lock()
            .unwrap()
            .with_replica(1, "/source", roots, service.site, |roster| {
                let mut doc = path.fixture_message(&src, roster.head(), QUESTION)?;
                doc["thread"] = json!("example-thread");
                let queue = |r: &mut Replica<'_>, proof| path.queue_message(&src, r, proof);
                assert!(queue(roster, sign(key.signer, &doc)?).is_err());
                for (field, value) in [
                    ("kind", json!("alfred.handoff.send.v1")),
                    ("button", json!("Approve")),
                    ("expires", json!(0)),
                    ("id", json!(vec![0; 16])),
                    ("text", json!("")),
                    ("text", json!("Do not load\nAttached image: /fixture.png")),
                    ("head", json!({"revision":0,"digest":vec![0;32]})),
                ] {
                    let mut invalid = doc.clone();
                    invalid[field] = value;
                    assert!(
                        queue(roster, sign(service.signer, &invalid)?).is_err(),
                        "{field}"
                    );
                }
                let mut changed = doc.clone();
                changed["thread"] = json!("other");
                let mut modified = sign(service.signer, &doc)?;
                modified.payload = changed.to_string();
                assert!(queue(roster, modified).is_err());
                let message = queue(roster, sign(service.signer, &doc)?)?;
                assert!(message == queue(roster, sign(service.signer, &doc)?)?);
                assert!(queue(roster, sign(service.signer, &changed)?).is_err());
                Ok(message)
            })
            .unwrap();
        let view = PersonalAssistantView::from(&src.personal_get(&id).unwrap());
        assert!(!view.extra.contains_key("alfredOutgoingV1"));
        message
    };
    drop((src, dst));

    // Lose the first signed receipt after the home commits. Reconnect and
    // send exactly the same locally saved note under a fresh stream proof.
    if case == Scenario::LostReceipt {
        let pc = pc_saved.open(&device.service);
        let home = home_saved.open(&roots.home);
        let local = Local {
            store: &pc,
            uid: 1,
            folder: "/source",
            roots,
            site: service.site,
        };
        let src = temp.reopen("source");
        let dst = temp.reopen("home");
        let receiver = Transfer {
            store: &home,
            host: &dst,
            path: &path,
        };
        let (out, incoming) = dial(&client, &server, ALPN).await;
        let lost = async {
            let (mut wire, link) = local.answer(out.clone(), service, key).await.unwrap();
            let bytes = local
                .linked(&mut wire, &link, |_, channel| {
                    let turn = path.begin(&src, channel)?;
                    path.send(&src, turn, false, channel, |doc| sign(service.signer, doc))
                })
                .unwrap()
                .unwrap();
            wire.output.write_all(&bytes).await.unwrap();
            wire.output.finish().unwrap();
            assert!(!wire.input.read_to_end(MAX_PROOF).await.unwrap().is_empty());
            wire.complete = true;
        };
        let ((), received) = tokio::join!(
            lost,
            receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
        );
        received.unwrap();
    }
    let pc = pc_saved.open(&device.service);
    let home = home_saved.open(&roots.home);
    let src = temp.reopen("source");
    let dst = temp.reopen("home");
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
    let send = || async {
        let (out, incoming) = dial(&client, &server, ALPN).await;
        let (sent, received) = tokio::join!(
            sender.send(out.clone(), service, key, NEXT),
            receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
        );
        sent.unwrap();
        received.unwrap();
    };
    send().await;
    let a = src.personal_get(&id).unwrap();
    let sent = a.extra["alfredOutgoingV1"].as_array().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"].as_array().unwrap().len(), 16);
    assert_eq!(sent[0]["digest"].as_array().unwrap().len(), 32);
    assert!(sent[0].get("pending").unwrap().is_null());
    assert!(exchange_page(&dst, &target, queued, |_, _| Ok(())).is_err());
    let owner = HomeChat {
        home: &dst,
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(Notify::new());
    let tools = WorkerTools {
        reason: Arc::new({
            let release = release.clone();
            let calls = calls.clone();
            move |_, request, folders| {
                assert!(
                    case != Scenario::Budget,
                    "Called the provider after the budget was spent"
                );
                assert!(
                    folders.is_empty() && request.computer.is_none() && request.admin.is_none()
                );
                assert!(request.command_turn.is_none() && request.delegation_turn.is_none());
                assert_eq!(request.access, Some(apex_core::Access::Read));
                assert_eq!(request.turns.len(), 1);
                assert_eq!(request.turns[0].content, QUESTION);
                assert!(request.system.contains(MEMORY));
                assert!(request.system.contains("example-thread"));
                assert!(!request.system.contains("I can follow an assigned thread"));
                assert_eq!(calls.fetch_add(1, Ordering::SeqCst), 0);
                let release = release.clone();
                Box::pin(async move {
                    release.notified().await;
                    Ok(ReasonOut {
                        cost_micros: Some(43),
                        ..ReasonOut::text(REPLY)
                    })
                })
            }
        }),
        tool: Arc::new(|_| panic!("offered a tool")),
        execute: Arc::new(|_, _| panic!("executed an operation")),
    };
    if case == Scenario::Budget {
        dst.personal_configure(
            &target,
            serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
        )
        .unwrap();
        assert_eq!(
            owner.answer_next(&target, &tools).await.unwrap_err(),
            "Alfred needs permission to spend on this reply"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(dst.personal_get(&target).unwrap().costs.is_empty());
        return;
    }
    let answered = matches!(case, Scenario::LostReceipt | Scenario::Phone);
    let published = {
        let mut pending = Box::pin(owner.answer_next_ref(&target, &tools));
        tokio::select! {
            biased;
            _ = &mut pending => panic!("Missing provider wait"),
            _ = tokio::task::yield_now() => {}
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(owner.answer_next(&target, &tools).await.is_err());
        match case {
            Scenario::Forget => {
                let fact = src
                    .personal_get(&id)
                    .unwrap()
                    .facts
                    .last()
                    .unwrap()
                    .id
                    .clone();
                src.personal_memory_forget(&id, &fact).unwrap();
                send().await;
            }
            Scenario::Reset => {
                dst.personal_conversation_new(&target).unwrap();
            }
            Scenario::Remove => {
                let notice = pc
                    .try_lock()
                    .unwrap()
                    .with_replica(1, "/source", roots, service.site, |roster| {
                        roster.removal_request(Target::Computer(agreement), service.signer)
                    })
                    .unwrap();
                home.try_lock()
                    .unwrap()
                    .with_replica(1, "/home", roots, Site::Home, |roster| {
                        roster.observe(notice)
                    })
                    .unwrap();
            }
            _ => (),
        }
        if case != Scenario::Interrupted {
            let reading = home.lock().await;
            release.notify_one();
            tokio::select! {
                biased;
                _ = &mut pending => panic!("Unrelated read lost the reply"),
                _ = tokio::task::yield_now() => {}
            }
            if case == Scenario::InterruptedAfterUsage {
                drop(pending);
                drop(reading);
                None
            } else {
                drop(reading);
                let answer = pending.await;
                if answered {
                    assert!(answer.as_ref().is_ok_and(|r| *r == Some(queued)));
                } else {
                    assert!(answer.is_err());
                }
                assert_eq!(
                    dst.personal_get(&target)
                        .unwrap()
                        .costs
                        .last()
                        .unwrap()
                        .micros,
                    Some(43)
                );
                answer.ok().flatten()
            }
        } else {
            None
        }
    };
    drop((dst, home));
    let dst = temp.reopen("home");
    let home = home_saved.open(&roots.home);
    let owner = HomeChat {
        home: &dst,
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    let again = owner.answer_next(&target, &tools).await;
    if case == Scenario::Remove {
        assert!(again.is_err());
    } else {
        assert_eq!(again, Ok(false));
    }
    let a = dst.personal_get(&target).unwrap();
    assert!(a.events.is_empty() && a.tasks.is_empty());
    if case == Scenario::InterruptedAfterUsage {
        assert_eq!(a.costs.len(), 1);
        assert_eq!(a.costs[0].source, CostSource::Reported);
        assert_eq!(a.costs[0].micros, Some(43));
        assert_eq!(owner.answer_next(&target, &tools).await, Ok(false));
        assert_eq!(dst.personal_get(&target).unwrap().costs, a.costs);
    }
    if case == Scenario::Interrupted {
        assert_eq!(a.costs.len(), 1);
        let cost = &a.costs[0];
        assert_eq!(cost.source, CostSource::Unknown);
        assert_eq!(cost.micros, None);
        assert_eq!(cost.endpoint, "api.openai.com");
        assert!(cost.bytes_out > 0);
    }
    assert!(!PersonalAssistantView::from(&a)
        .extra
        .contains_key("alfredChatV1"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let check = |rows: &[History]| {
        let count = |words: &str| {
            rows.iter()
                .filter(|r| matches!(r, History::Quote { text, .. } if text==words))
                .count()
        };
        assert_eq!(count(QUESTION), 1);
        assert_eq!(count(REPLY), usize::from(answered));
        assert_eq!(
            rows.iter()
                .filter(
                    |r| matches!(r,History::Quote {text,..} if text.contains("confirm this reply"))
                )
                .count(),
            usize::from(!answered)
        );
    };
    let from = if case == Scenario::Phone {
        let first = page(&dst, &target, 0, 100, |_, _| Ok(())).unwrap();
        assert_eq!(first.quotes.len(), 100);
        assert!(!first.quotes.iter().any(
            |r| matches!(r, History::Quote { text, .. } if text == QUESTION || text == REPLY)
        ));
        assert!(!first.memories.is_empty());
        100
    } else {
        0
    };
    check(&page(&dst, &target, from, 10, |_, _| Ok(())).unwrap().quotes);
    let reader = reads::Reader {
        store: &pc,
        local: service,
    };
    let hub = reads::Home {
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    let (out, incoming) = dial(&client, &server, reads::ALPN).await;
    if case == Scenario::Remove {
        // Suspension prevents even opening a stream to this peer.
        assert!(hub
            .deliver(incoming, &dst, &target, from, 10)
            .await
            .unwrap_err()
            .contains("current Alfred membership"));
        return;
    }
    let (sent, read) = tokio::join!(
        hub.deliver(incoming.clone(), &dst, &target, from, 10),
        reader.receive(out.clone(), |rows| {
            assert!(case != Scenario::Remove);
            check(rows);
            assert_eq!(
                rows.iter()
                    .any(|r| matches!(r,History::Memory {text,..} if text==MEMORY)),
                from == 0 && case != Scenario::Forget
            );
            Ok(())
        })
    );
    assert_eq!(sent.unwrap(), read.unwrap());

    if !answered {
        // An unconfirmed status appears in history but is never an answer.
        assert!(exchange_page(&dst, &target, queued, |_, _| Ok(())).is_err());
    }
    if case != Scenario::Phone {
        return;
    }

    // This reader is independent of the sending computer. Reopen its own
    // journal and use the home publication reference after the home restart.
    let phone_saved = Saved::new(mobile_journal);
    let phone_store = phone_saved.open(&roots.phone);
    let reader = reads::Reader {
        store: &phone_store,
        local: phone,
    };
    let message = published.unwrap();
    let (out, incoming) = dial(&mobile, &server, reads::ALPN).await;
    let deliver = || hub.deliver_exchange(incoming.clone(), &dst, &target, message);
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive(out.clone(), |rows| {
            assert!(phone_store.try_lock().is_err());
            check(rows);
            let [History::Quote {
                id: question,
                role: sender,
                ..
            }, History::Quote {
                id: answer,
                role: author,
                ..
            }] = rows
            else {
                panic!("Expected only the question and its answer")
            };
            assert_eq!((sender.as_str(), author.as_str()), ("human", "assistant"));
            let prefix = question.strip_suffix("-1").unwrap();
            assert!(prefix.starts_with("chat/"));
            assert_eq!(answer.strip_suffix("-2"), Some(prefix));
            Ok(())
        })
    );
    assert_eq!(sent.unwrap(), 2);
    assert_eq!(read.unwrap(), 2);

    // A fresh proof on this same connection must respect the phone's local
    // removal even before it reaches the home. The reference grants no read.
    let notice = phone_store
        .try_lock()
        .unwrap()
        .with_replica(1, "/phone", roots, Site::Phone, |roster| {
            roster.removal_request(Target::Phone, phone.signer)
        })
        .unwrap();
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive(out.clone(), |_| panic!("Presented after removal"))
    );
    assert!(read.unwrap_err().contains("not current"));
    assert!(sent.is_err());
    home.try_lock()
        .unwrap()
        .with_replica(1, "/home", roots, Site::Home, |roster| {
            roster.observe(notice)
        })
        .unwrap();
    assert!(deliver()
        .await
        .unwrap_err()
        .contains("current Alfred membership"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn phone_reads_only_the_published_exchange_beyond_the_first_page_until_removal() {
    conversation(Scenario::Phone).await;
}

#[tokio::test]
async fn signed_send_lost_receipt_and_restarted_home_answer_once_without_acting() {
    conversation(Scenario::LostReceipt).await;
}

#[tokio::test]
async fn interrupted_claim_is_unknown_and_never_replayed_after_restart() {
    conversation(Scenario::Interrupted).await;
    conversation(Scenario::InterruptedAfterUsage).await;
}

#[tokio::test]
async fn withdrawal_and_removal_during_inference_suppress_the_reply() {
    for case in [Scenario::Forget, Scenario::Remove, Scenario::Reset] {
        conversation(case).await;
    }
}

#[tokio::test]
async fn budget_changed_after_admission_stops_the_provider_call() {
    conversation(Scenario::Budget).await;
}
