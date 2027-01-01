//! A real membership and loopback transports. Only the local Send
//! gesture and inference are fixtures. No provider, renderer or command.
use super::*;
use apex_host::{
    one_alfred::handoff::{
        catchup_page, exchange_page, HomeChat, ReplyProvider, ReplyStep, MAX_CATCHUP_EXCHANGES,
    },
    personal::{CostSource, PersonalAssistantView},
    personal_worker::{ReasonOut, WorkerTools},
    test_support::protected_fixture_path,
};
use apex_provenance::alfred_membership::roster::Target;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

const QUESTION: &str = "yes";
const REPLY: &str = r#"{"reply":"An answer","task":{"argv":["noop"]}}"#;

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    RestoredAssistant,
    RestoredDuringCall,
    RestoredMemory,
    LostReservation,
    LostReceipt,
    Phone,
    Catchup,
    Interrupted,
    InterruptedAfterUsage,
    Forget,
    Remove,
    Reset,
    Budget,
    WithdrawBeforeBody,
    CancelBeforeBody,
    WakeBeforeBody,
    BudgetBeforeBody,
    StyleBeforeBody,
    ResetBeforeBody,
    LocalApi,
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
    let (dst, target) = if case == Scenario::LocalApi {
        temp.machine_with_backend(
            "home",
            json!({
                "kind":"open_ai_compatible", "base_url":"https://api.openai.com/v1",
                "api_key_env":"OPENAI_API_KEY", "model":"text-fixture"
            }),
        )
    } else {
        temp.machine("home")
    };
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
    assert!(catchup_page(&dst, &target, |_, _| Ok(()))
        .unwrap()
        .quotes
        .is_empty());
    let owner = HomeChat {
        home: &dst,
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    if matches!(case, Scenario::LocalApi | Scenario::RestoredDuringCall) {
        pc.lock()
            .await
            .with_replica(1, "/source", roots, service.site, |roster| {
                let message = path.fixture_message(&src, roster.head(), "Second question")?;
                path.queue_message(&src, roster, sign(service.signer, &message)?)
            })
            .unwrap();
        send().await;
    }
    if case == Scenario::LocalApi {
        // Fail before the transport exists. This known-unsent question
        // should be retrievable once the provider is available again.
        let unavailable = owner
            .advance(&target, &ReplyProvider::Loopback(0), || true)
            .await;
        assert!(matches!(unavailable,Err(reason) if reason == "Test provider unavailable"));
        // Keep this local port reserved but not listening. No other test
        // can acquire the port or accidentally receive the request.
        let offline = tokio::net::TcpSocket::new_v4().unwrap();
        offline.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let unavailable = ReplyProvider::Loopback(offline.local_addr().unwrap().port());
        assert!(owner.advance(&target, &unavailable, || true).await.is_err());
        // Expire the transport after connection, at the last policy check
        // before release. A request for the body is not proof of dispatch.
        let peer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connected = ReplyProvider::Loopback(peer.local_addr().unwrap().port());
        let checks = std::cell::Cell::new(0);
        let mut connecting = Box::pin(owner.advance(&target, &connected, || {
            use futures::FutureExt;
            checks.set(checks.get() + 1);
            if checks.get() == 3 {
                // The claim and the header check passed. Advance the
                // paused clock synchronously without yielding the lock.
                tokio::time::pause();
                let before = tokio::time::Instant::now();
                let limit = std::time::Duration::from_secs(121);
                let _ = tokio::time::advance(limit).now_or_never();
                assert!(before.elapsed() >= limit);
                tokio::time::resume();
            }
            true
        }));
        // Hold the request at connection setup. An unrelated appearance
        // edit must not turn a known-unsent timeout into a lost question.
        // The current-thread runtime cannot drive the loopback socket until
        // we yield. Avoid an earlier yield from the task's cooperative budget.
        assert!(futures::poll!(tokio::task::unconstrained(&mut connecting)).is_pending());
        assert_eq!(checks.get(), 2);
        let claimed = dst.personal_get(&target).unwrap().revision;
        let changed = dst
            .personal_configure(
                &target,
                serde_json::from_value(json!({"look":{"color":"#123456"}})).unwrap(),
            )
            .unwrap();
        assert!(changed.assistant.revision > claimed);
        let expired = connecting.await;
        assert!(checks.get() >= 3);
        assert!(expired.is_err());
        let assistant = dst.personal_get(&target).unwrap();
        let rows = assistant.extra["alfredChatV1"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row["reply"] == "Waiting"));
        assert!(dst.personal_get(&target).unwrap().costs.is_empty());
        let first = local_api_reply(&owner, &target, false).await;
        assert!(matches!(first,ReplyStep::Published(message) if message == queued));
        let costs = dst.personal_get(&target).unwrap().costs;
        assert_eq!(costs.len(), 1);
        assert_eq!(costs[0].micros, Some(43));
        // The previous exact charge cannot waive this model's consent for
        // unknown prices. Change that setting after the second body arrives.
        dst.personal_configure(
            &target,
            serde_json::from_value(json!({
                "budget":{"dailyLimitMicros":10000,"unknownCostOk":true}
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(matches!(
            local_api_reply(&owner, &target, true).await,
            ReplyStep::Unconfirmed
        ));
        let costs = dst.personal_get(&target).unwrap().costs;
        assert_eq!(costs.len(), 2);
        assert_eq!(costs[1].source, CostSource::Unknown);
        assert!(matches!(
            owner
                .advance(&target, &ReplyProvider::Loopback(0), || true)
                .await,
            Ok(ReplyStep::Idle)
        ));
        return;
    }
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
    if case == Scenario::LostReservation {
        let protected = Journal::open(&home_saved.0.borrow(), &roots.home).unwrap();
        let failing = Mutex::new(
            Store::new(protected, |journal| {
                home_saved.0.replace(serde_json::to_vec(journal).unwrap());
                Err("Lost durable dispatch acknowledgement".into())
            })
            .unwrap(),
        );
        let uncertain = HomeChat {
            home: &dst,
            store: &failing,
            uid: 1,
            folder: "/home",
            roots,
        };
        release.notify_one();
        assert!(uncertain.answer_next(&target, &tools).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let reopened = home_saved.open(&roots.home);
        let recovered = HomeChat {
            store: &reopened,
            ..owner
        };
        assert!(!recovered.answer_next(&target, &tools).await.unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        return;
    }
    if case == Scenario::RestoredMemory {
        let backup = ["personal-assistants.json", "alfred-history-v1.json"].map(|name| {
            let file = protected_fixture_path(&temp.0.join("home/saved-chats-v1").join(name));
            let bytes = std::fs::read(&file).unwrap();
            (file, bytes)
        });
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
        drop((dst, home));
        for (file, bytes) in backup {
            std::fs::write(file, bytes).unwrap();
        }
        let restored = temp.reopen("home");
        let reopened = home_saved.open(&roots.home);
        let owner = HomeChat {
            home: &restored,
            store: &reopened,
            uid: 1,
            folder: "/home",
            roots,
        };
        reopened
            .try_lock()
            .unwrap()
            .with_replica(1, "/home", roots, Site::Home, |r| {
                assert!(Handoff::joined_sources(&restored, &target, r).is_err());
                assert!(
                    apex_host::one_alfred::handoff::page(&restored, &target, 0, 10, r).is_err()
                );
                Ok(())
            })
            .unwrap();
        release.notify_one();
        assert!(owner
            .answer_next(&target, &tools)
            .await
            .unwrap_err()
            .contains("withdrawals"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        return;
    }
    if matches!(
        case,
        Scenario::RestoredAssistant | Scenario::RestoredDuringCall
    ) {
        let file =
            protected_fixture_path(&temp.0.join("home/saved-chats-v1/personal-assistants.json"));
        dst.personal_configure(
            &target,
            serde_json::from_value(json!({
                "budget":{"dailyLimitMicros":43,"unknownCostOk":true}
            }))
            .unwrap(),
        )
        .unwrap();
        let mut pending = Box::pin(owner.answer_next(&target, &tools));
        if case == Scenario::RestoredDuringCall {
            tokio::select! {
                biased;
                _ = &mut pending => panic!("Missing provider wait"),
                _ = tokio::task::yield_now() => {}
            }
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
        let before = std::fs::read(&file).unwrap();
        release.notify_one();
        assert!(pending.await.unwrap());
        assert_eq!(dst.personal_get(&target).unwrap().costs[0].micros, Some(43));
        if case == Scenario::RestoredDuringCall {
            assert!(owner
                .answer_next(&target, &tools)
                .await
                .unwrap_err()
                .contains("permission to spend"));
        }
        drop((dst, home));
        // A restore can return an already billed signed Send to Waiting.
        // The home journal lives outside this ordinary app backup.
        std::fs::write(file, before).unwrap();
        let restored = temp.reopen("home");
        let reopened = home_saved.open(&roots.home);
        let owner = HomeChat {
            home: &restored,
            store: &reopened,
            uid: 1,
            folder: "/home",
            roots,
        };
        // Accounting was restored too. Refuse subsequent spending even when
        // the restored assistant has enough apparent budget to dispatch.
        for _ in 0..2 {
            assert!(owner
                .answer_next(&target, &tools)
                .await
                .unwrap_err()
                .contains("settlement"));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        return;
    }
    if matches!(
        case,
        Scenario::WithdrawBeforeBody
            | Scenario::CancelBeforeBody
            | Scenario::WakeBeforeBody
            | Scenario::BudgetBeforeBody
            | Scenario::StyleBeforeBody
            | Scenario::ResetBeforeBody
    ) {
        // A Codex CLI fixture has the same host label as the direct API.
        // The real provider must defer it without resolving any credentials
        // or consuming the question from the queue.
        let refusal = owner
            .advance(&target, &ReplyProvider::Direct, || true)
            .await;
        assert!(matches!(refusal,Err(ref reason) if reason.contains("direct OpenAI")));
        let demand = Arc::new(Notify::new());
        let provider = ReplyProvider::Fixture {
            tools: tools.clone(),
            before_body: Some(demand.clone()),
        };
        let current = std::cell::Cell::new(true);
        let mut pending = Box::pin(owner.advance(&target, &provider, || current.get()));
        tokio::select! {
            biased;
            _ = &mut pending => panic!("request did not wait for the transport"),
            _ = tokio::task::yield_now() => {}
        }
        assert!(owner.answer_next(&target, &tools).await.is_err());
        match case {
            Scenario::WithdrawBeforeBody => {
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
            Scenario::BudgetBeforeBody => {
                dst.personal_configure(
                    &target,
                    serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
                )
                .unwrap();
            }
            Scenario::WakeBeforeBody => current.set(false),
            Scenario::StyleBeforeBody => {
                dst.personal_configure(
                    &target,
                    serde_json::from_value(json!({"style":"Answer very briefly"})).unwrap(),
                )
                .unwrap();
            }
            Scenario::ResetBeforeBody => {
                dst.personal_conversation_new(&target).unwrap();
            }
            _ => (),
        }
        if case == Scenario::CancelBeforeBody {
            drop(pending);
        } else {
            demand.notify_one();
            assert!(matches!(pending.await, Ok(ReplyStep::Unconfirmed)));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(dst.personal_get(&target).unwrap().costs.is_empty());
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
        assert_eq!(owner.answer_next(&target, &tools).await, Ok(false));
        assert!(dst.personal_get(&target).unwrap().costs.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        return;
    }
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
    let answered = matches!(
        case,
        Scenario::LostReceipt | Scenario::Phone | Scenario::Catchup
    );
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
    if case == Scenario::Catchup {
        // Discard the volatile reference. Both ends must reopen from disk.
        drop(pc);
        catchup(
            &temp,
            &target,
            &server,
            &home_saved,
            (&client, service, &pc_saved, agreement),
            (&mobile, phone, mobile_journal),
            &tools,
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        return;
    }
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
        if case == Scenario::Interrupted {
            let (sent, read) = tokio::join!(
                hub.deliver_catchup(incoming.clone(), &dst, &target),
                reader.receive_catchup(out.clone(), &target, |rows| {
                    check(rows);
                    assert!(matches!(&rows[1], History::Quote {role, ..} if role == "system"));
                    Ok(())
                })
            );
            assert_eq!((sent.unwrap(), read.unwrap()), (2, 2));
        }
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

// Fill just the isolated, shut-down fixture. Sign each distinct question.
// Their times run backwards, their statuses interleave, and the oldest
// question is still pending when a later one has already been presented.
fn fill_chat(temp: &Temp, source: Installation<'_>) {
    let file = protected_fixture_path(&temp.0.join("home/saved-chats-v1/personal-assistants.json"));
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let entries = doc["assistants"][0]["alfredChatV1"].as_array_mut().unwrap();
    let mut entry = entries[0].clone();
    let mut note: serde_json::Value =
        serde_json::from_str(entry["note"]["payload"].as_str().unwrap()).unwrap();
    let issued = note["issued"].as_u64().unwrap();
    let expires = note["expires"].as_u64().unwrap();
    for n in 1..MAX_CATCHUP_EXCHANGES {
        let age = n as u64 * 1_000;
        note["issued"] = json!(issued - age);
        note["expires"] = json!(expires - age);
        note["id"] = json!(vec![n as u8; 16]);
        note["text"] = json!(format!("Earlier question {n}"));
        entry["note"] = json!(sign(source.signer, &note).unwrap());
        entry["reply"] = if n + 1 == MAX_CATCHUP_EXCHANGES {
            json!("Waiting")
        } else {
            json!({"Unknown": {"at": issued - 1}})
        };
        entries.push(entry.clone());
    }
    std::fs::write(file, serde_json::to_vec(&doc).unwrap()).unwrap();
}

async fn catchup(
    temp: &Temp,
    target: &str,
    server: &Endpoint,
    home_saved: &Saved,
    (client, service, pc_saved, agreement): (&Endpoint, Installation<'_>, &Saved, [u8; 16]),
    (mobile, phone, journal): (&Endpoint, Installation<'_>, Journal),
    tools: &WorkerTools,
) {
    let roots = service.roots;
    let home = home_saved.open(&roots.home);
    let hub = reads::Home {
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    let (out, incoming) = dial(client, server, reads::ALPN).await;
    let initial = pc_saved.0.borrow().clone();
    {
        let dst = temp.reopen("home");
        let store = pc_saved.open(&signing_identity(service.signer));
        let reader = reads::Reader {
            store: &store,
            local: service,
        };
        let deliver = || hub.deliver_catchup(incoming.clone(), &dst, target);

        // An ordinary page cannot replace a catch-up checkpoint. The reader
        // refuses its first row and may stop the stream before the home FIN.
        let (_, read) = tokio::join!(
            hub.deliver(incoming.clone(), &dst, target, 0, 1),
            reader.receive_catchup(out.clone(), target, |_| panic!("Incomplete exchange"))
        );
        assert!(read.unwrap_err().contains("Invalid Alfred history"));
        assert_eq!(*pc_saved.0.borrow(), initial);

        // A clean transport acknowledgement can precede a refused display.
        // The next proof must still present this exact exchange.
        let (sent, read) = tokio::join!(
            deliver(),
            reader.receive_catchup(out.clone(), target, |_| Err("Display closed".into()))
        );
        assert_eq!(sent.unwrap(), 2);
        assert_eq!(read.unwrap_err(), "Display closed");
        assert_eq!(*pc_saved.0.borrow(), initial);
        let (sent, read) = tokio::join!(
            deliver(),
            reader.receive_catchup(out.clone(), target, |rows| {
                assert!(store.try_lock().is_err());
                assert!(matches!(rows,
                    [History::Quote { text: q, .. }, History::Quote { text: a, .. }]
                        if q == QUESTION && a == REPLY
                ));
                Ok(())
            })
        );
        assert_eq!((sent.unwrap(), read.unwrap()), (2, 2));
    }
    let saved = pc_saved.0.borrow().clone();
    let checkpoint = std::str::from_utf8(&saved).unwrap();
    assert_ne!(saved, initial);
    assert!(!checkpoint.contains(QUESTION) && !checkpoint.contains("An answer"));
    // The native caller has no cursor bytes. Reopen the serialized journal.
    let store = pc_saved.open(&signing_identity(service.signer));
    let reader = reads::Reader {
        store: &store,
        local: service,
    };
    fill_chat(temp, service);
    let dst = temp.reopen("home");
    let deliver = || hub.deliver_catchup(incoming.clone(), &dst, target);
    let full = 2 * MAX_CATCHUP_EXCHANGES;

    let (_, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), "other-assistant", |_| panic!(
            "Wrong assistant"
        ))
    );
    assert!(read.unwrap_err().contains("Invalid Alfred history"));
    assert_eq!(*pc_saved.0.borrow(), saved);
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), target, |rows| {
            assert!(rows.iter().all(|r| matches!(r, History::Quote {text, ..}
                if text != QUESTION && text != REPLY && text != MEMORY)));
            Ok(())
        })
    );
    assert_eq!((sent, read), (Ok(full - 2), Ok(full - 4)));

    // A reset retires the oldest pending question without another model call.
    dst.personal_conversation_new(target).unwrap();
    let owner = HomeChat {
        home: &dst,
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
    };
    assert_eq!(owner.answer_next(target, tools).await, Ok(false));
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), target, |rows| {
            assert!(matches!(rows,
                [History::Quote {text, ..}, History::Quote {role, ..}]
                    if text == &format!("Earlier question {}", MAX_CATCHUP_EXCHANGES - 1)
                        && role == "system"
            ));
            Ok(())
        })
    );
    assert_eq!((sent, read), (Ok(full), Ok(2)));
    let saved = pc_saved.0.borrow().clone();
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), target, |_| panic!("Duplicate replay"))
    );
    assert_eq!((sent, read), (Ok(full), Ok(0)));

    assert_eq!(*pc_saved.0.borrow(), saved);

    // The phone missed all earlier streams. It gets the entire bounded set.
    let phone_saved = Saved::new(journal);
    let phone_store = phone_saved.open(&roots.phone);
    let mobile_reader = reads::Reader {
        store: &phone_store,
        local: phone,
    };
    let (peer, channel) = dial(mobile, server, reads::ALPN).await;
    let (sent, read) = tokio::join!(
        hub.deliver_catchup(channel.clone(), &dst, target),
        mobile_reader.receive_catchup(peer.clone(), target, |rows| {
            assert_eq!(rows.len(), full);
            Ok(())
        })
    );
    assert_eq!((sent, read), (Ok(full), Ok(full)));

    // Restore a different signed exchange into a full disposable home.
    drop(dst);
    let file = protected_fixture_path(&temp.0.join("home/saved-chats-v1/personal-assistants.json"));
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let entry = &mut doc["assistants"][0]["alfredChatV1"][1];
    let mut note: serde_json::Value =
        serde_json::from_str(entry["note"]["payload"].as_str().unwrap()).unwrap();
    note["id"] = json!([255, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    note["text"] = json!("Question from a different backup");
    entry["note"] = json!(sign(service.signer, &note).unwrap());
    std::fs::write(file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let dst = temp.reopen("home");
    let deliver = || hub.deliver_catchup(incoming.clone(), &dst, target);
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), target, |rows| {
            assert!(matches!(rows,
                [History::Quote { text, .. }, History::Quote { role, .. }]
                    if text == "Question from a different backup" && role == "system"
            ));
            Ok(())
        })
    );
    assert_eq!((sent, read), (Ok(full), Ok(2)));
    assert_ne!(*pc_saved.0.borrow(), saved);

    store
        .try_lock()
        .unwrap()
        .with_replica(1, "/source", roots, service.site, |r| r.off())
        .unwrap();
    let (sent, read) = tokio::join!(
        deliver(),
        reader.receive_catchup(out.clone(), target, |_| panic!("Presented after local Off"))
    );
    assert!(sent.is_err());
    assert!(read.unwrap_err().contains("not current"));
    let journal: serde_json::Value = serde_json::from_slice(&pc_saved.0.borrow()).unwrap();
    let (_, checkpoint) = journal["documents"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.contains("alfred-checkpoints-v1.json"))
        .unwrap();
    assert_eq!(checkpoint["value"], json!({"owner":null,"entries":{}}));

    // The computer's signed removal arrives at the home while the phone
    // is reading. Wait for flow-control updates well past the challenge,
    // with the 256-byte window still much smaller than the full snapshot.
    let notice = store
        .try_lock()
        .unwrap()
        .with_replica(1, "/source", roots, service.site, |r| {
            r.removal_request(Target::Computer(agreement), service.signer)
        })
        .unwrap();
    // The phone still has the pre-restore checkpoint and is missing one reply.
    let prior = phone_saved.0.borrow().clone();
    let interrupt = async {
        use std::future::{poll_fn, Future};
        let start = channel.stats().frame_rx.max_stream_data;
        let mut sending = std::pin::pin!(hub.deliver_catchup(channel.clone(), &dst, target));
        poll_fn(|cx| {
            assert!(sending.as_mut().poll(cx).is_pending());
            if channel.stats().frame_rx.max_stream_data >= start + 16 {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
        home.try_lock()
            .unwrap()
            .with_replica(1, "/home", roots, Site::Home, |r| r.observe(notice))
            .unwrap();
        sending.await
    };
    let (sent, read) = tokio::join!(
        interrupt,
        mobile_reader.receive_catchup(peer, target, |_| panic!("Partial display"))
    );
    assert!(sent.unwrap_err().contains("no longer current"));
    assert!(read.unwrap_err().contains("Incomplete Alfred history"));
    assert_eq!(*phone_saved.0.borrow(), prior);
}

#[tokio::test]
async fn per_reader_catchup_handles_failed_display_restart_late_completion_full_queue_and_local_off(
) {
    conversation(Scenario::Catchup).await;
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
async fn restoring_acknowledged_withdrawals_blocks_shared_reads_and_model_context() {
    conversation(Scenario::RestoredMemory).await;
}

#[tokio::test]
async fn an_uncertain_dispatch_reservation_never_releases_the_prompt() {
    conversation(Scenario::LostReservation).await;
}

#[tokio::test]
async fn restoring_an_older_assistant_does_not_repeat_a_paid_send() {
    conversation(Scenario::RestoredAssistant).await;
}

#[tokio::test]
async fn restoring_an_inflight_call_cannot_erase_the_spending_limit_for_a_later_send() {
    conversation(Scenario::RestoredDuringCall).await;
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

#[tokio::test]
async fn withdrawal_budget_and_wake_while_preparing_never_release_the_prompt() {
    for case in [
        Scenario::WithdrawBeforeBody,
        Scenario::BudgetBeforeBody,
        Scenario::WakeBeforeBody,
    ] {
        conversation(case).await;
    }
}

#[tokio::test]
async fn changed_instructions_or_reset_before_body_never_release_the_prompt() {
    conversation(Scenario::StyleBeforeBody).await;
    conversation(Scenario::ResetBeforeBody).await;
}

#[tokio::test]
async fn cancelled_before_body_is_unbilled_and_not_replayed_after_restart() {
    conversation(Scenario::CancelBeforeBody).await;
}

#[tokio::test]
async fn setup_refusal_preserves_the_signed_question_and_price_revocation_suppresses_a_live_answer()
{
    conversation(Scenario::LocalApi).await;
}

async fn local_api_reply<F: FnMut(&mut Journal) -> Result<(), String>>(
    owner: &HomeChat<'_, F>,
    assistant: &str,
    revoke: bool,
) -> ReplyStep {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = ReplyProvider::Loopback(listener.local_addr().unwrap().port());
    let receive = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(socket);
        let mut length = None;
        loop {
            let mut line = String::new();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let lower = line.to_lowercase();
            assert!(!lower.starts_with("authorization:"));
            if let Some(n) = lower.strip_prefix("content-length: ") {
                length = Some(n.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; length.unwrap()];
        stream.read_exact(&mut body).await.unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["store"], false);
        assert!(payload["tools"].is_null());
        assert!(payload["input"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(MEMORY));
        assert_eq!(
            payload["input"][1]["content"][0]["text"],
            if revoke { "Second question" } else { QUESTION }
        );
        let mut usage = json!({"input_tokens":24,"output_tokens":6});
        if revoke {
            owner
                .home
                .personal_configure(
                    assistant,
                    serde_json::from_value(json!({
                        "budget":{"dailyLimitMicros":10000,"unknownCostOk":false}
                    }))
                    .unwrap(),
                )
                .unwrap();
        } else {
            usage["cost"] = json!(0.000043);
        }
        let result=json!({"status":"completed","usage":usage,
            "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"One answer"}]}]
        }).to_string();
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{result}",
            result.len()
        );
        stream.get_mut().write_all(reply.as_bytes()).await.unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (outcome, ()) = tokio::join!(owner.advance(assistant, &provider, || true), receive);
        outcome.unwrap()
    })
    .await
    .unwrap()
}
