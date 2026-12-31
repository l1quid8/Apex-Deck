//! Two computers, a separate home and a phone. The sender has no copy of
//! the requested thread. Only the target can read it.
use super::*;
use apex_host::{
    one_alfred::handoff::{exchange_page, HomeChat},
    personal_worker::WorkerTools,
    test_support::{protected_fixture_path, seed_alfred_status_thread},
};
use apex_provenance::alfred_membership::roster::Target;

const THREAD: &str = "target-only";

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Restart,
    RemoveSender,
    Cancel,
    Reset,
    Ordinary,
    Expire,
    LostRoute,
    OtherAssistant,
    Refusal,
}

#[tokio::test]
async fn routed_chat_survives_restart_and_delivers_one_saved_answer_to_the_phone(
) -> Result<(), String> {
    exercise_signed(Scenario::Restart).await
}

#[tokio::test]
async fn signed_chat_respects_stop_reset_and_request_age_without_reading() -> Result<(), String> {
    exercise_signed(Scenario::Cancel).await?;
    exercise_signed(Scenario::Reset).await?;
    exercise_signed(Scenario::Expire).await
}

#[tokio::test]
async fn renewed_target_cannot_return_a_result_for_a_departed_sender() -> Result<(), String> {
    exercise_signed(Scenario::RemoveSender).await
}

#[tokio::test]
async fn ordinary_send_with_identical_words_and_thread_cannot_route_work() -> Result<(), String> {
    exercise_signed(Scenario::Ordinary).await
}

#[tokio::test]
async fn missing_route_or_another_home_assistant_cannot_restart_a_read() -> Result<(), String> {
    exercise_signed(Scenario::LostRoute).await?;
    exercise_signed(Scenario::OtherAssistant).await
}

#[tokio::test]
async fn refused_ticket_does_not_starve_a_later_stop() -> Result<(), String> {
    exercise_signed(Scenario::Refusal).await
}

async fn exercise_signed(case: Scenario) -> Result<(), String> {
    let (mac, pc, server, mobile) = tokio::join!(endpoint(), endpoint(), endpoint(), endpoint());
    let (main, mac_key, pc_key, mac_link, pc_link) =
        (new_key()?, new_key()?, new_key()?, new_key()?, new_key()?);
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
        folder: "/source",
        site: Site::Computer(Computer {
            endpoint: *mac.id().as_bytes(),
            service: signing_identity(&mac_key),
            link: signing_identity(&mac_link),
        }),
        signer: &mac_key,
        ..phone
    };
    let target = Installation {
        folder: "/target",
        site: Site::Computer(Computer {
            endpoint: *pc.id().as_bytes(),
            service: signing_identity(&pc_key),
            link: signing_identity(&pc_link),
        }),
        signer: &pc_key,
        ..phone
    };
    let from_mac = Installation {
        signer: &mac_link,
        ..author
    };
    let from_pc = Installation {
        signer: &pc_link,
        ..target
    };
    let (agreement, mut a, mut h, mut m) = joined(author, phone);
    let (other, b) = join_computer(target, phone, &mut h, &mut m, Some((author, &mut a)));
    let (a, b, h, m) = (Saved::new(a), Saved::new(b), Saved::new(h), Saved::new(m));
    let source_store = a.open(&signing_identity(&mac_key));
    let phone_store = m.open(&roots.phone);
    let temp = Temp(std::env::temp_dir().join(format!(
        "apex-chat-status-{}",
        SecretKey::generate().public()
    )));
    let (src, src_id) = temp.machine("mac");
    let (dst, dst_id) = temp.machine("pc");
    let (hub, owner) = temp.machine("home");
    seed_alfred_status_thread(&dst, &dst_id, THREAD)?;
    let handoff = |agreement, service: Installation<'_>, id: &str, assistant: &str| {
        Handoff::new(
            roots.alfred,
            agreement,
            signing_identity(service.signer),
            roots.home,
            id.into(),
            assistant.into(),
            "api.openai.com".into(),
        )
    };
    let send_path = handoff(agreement, author, &src_id, &owner)?;
    let worker_owner = if case == Scenario::OtherAssistant {
        hub.personal_create(serde_json::from_value(json!({
            "name":"Other", "folder":temp.0.join("home/other"), "style":"",
            "profile":{"id":"p","display_name":"Provider","backend":{"kind":"agent","tool":"codex"},"access":"ask"}
        })).unwrap())?.id
    } else {
        owner.clone()
    };
    let target_path = handoff(other, target, &dst_id, &worker_owner)?;
    let message;
    let ticket;
    {
        let home = h.open(&roots.home);
        let worker_store = b.open(&signing_identity(&pc_key));
        for (endpoint, host, path, store, service, key) in [
            (&mac, &src, &send_path, &source_store, author, from_mac),
            (&pc, &dst, &target_path, &worker_store, target, from_pc),
        ] {
            let local = Transfer { store, host, path };
            let remote = Transfer {
                store: &home,
                host: &hub,
                path,
            };
            let (out, incoming) = dial(endpoint, &server, ALPN).await;
            let (sent, received) = tokio::join!(
                local.send(out, service, key, NEXT),
                remote.receive(incoming, 1, "/home", roots, server.secret_key())
            );
            sent?;
            received?;
        }
        message = source_store.try_lock().unwrap().with_replica(
            1,
            "/source",
            roots,
            author.site,
            |r| {
                let mut doc = send_path.fixture_status(&src, r.head(), THREAD)?;
                for (field, value) in [
                    ("text", json!("Stop the thread")),
                    ("button", json!("Send")),
                    ("thread", json!(null)),
                ] {
                    let mut bad = doc.clone();
                    bad[field] = value;
                    assert!(send_path
                        .queue_message(&src, r, sign(&mac_key, &bad)?)
                        .is_err());
                }
                if case == Scenario::Ordinary {
                    doc["kind"] = json!("alfred.chat.send.v1");
                    doc["button"] = json!("Send");
                }
                if case == Scenario::Expire {
                    for field in ["issued", "expires"] {
                        doc[field] = json!(doc[field].as_u64().unwrap() - 86_400_000);
                    }
                }
                let key = send_path.queue_message(&src, r, sign(&mac_key, &doc)?)?;
                if case == Scenario::Refusal {
                    let second = send_path.fixture_status(&src, r.head(), THREAD)?;
                    send_path.queue_message(&src, r, sign(&mac_key, &second)?)?;
                }
                Ok(key)
            },
        )?;
        let (out, incoming) = dial(&mac, &server, ALPN).await;
        let source = Transfer {
            store: &source_store,
            host: &src,
            path: &send_path,
        };
        let remote = Transfer {
            store: &home,
            host: &hub,
            path: &send_path,
        };
        let (sent, received) = tokio::join!(
            source.drain(out, author, from_mac, false),
            remote.receive_batch(incoming, 1, "/home", roots, server.secret_key())
        );
        let total = if case == Scenario::Refusal { 2 } else { 1 };
        assert_eq!(sent?, total);
        assert_eq!(received?, total);
        let queue = status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), true)?;
        let file =
            protected_fixture_path(&temp.0.join("home/saved-chats-v1/alfred-home-jobs-v1.json"));
        let initial = std::fs::read(&file).unwrap();
        let mut worker = status::Computer::new(&dst, &worker_store, &dst_id, target, from_pc, true);
        let (local, peer) = dial(&pc, &server, status::ALPN).await;
        let (offered, served) = tokio::join!(
            queue.exchange(peer.clone(), None),
            worker.serve(local.clone(), Some(THREAD)),
        );
        served?;
        let apex_host::one_alfred::status::ResultStep::Offered(hint) = offered? else {
            panic!("No thread offer")
        };
        // Pin the target while offline. Another signed computer connected
        // to the same home must never receive this thread's request.
        let (_unused, wrong) = dial(&mac, &server, status::ALPN).await;
        assert!(queue
            .advance_chat(&owner, std::slice::from_ref(&hint), &[wrong])
            .await?
            .is_none());
        if matches!(
            case,
            Scenario::Ordinary | Scenario::Expire | Scenario::OtherAssistant
        ) {
            assert!(queue.pending()?.is_empty());
            assert_eq!(worker.status_reads(), 0);
            let answer = exchange_page(&hub, &owner, message, |_, _| Ok(()));
            if case == Scenario::Expire {
                assert!(
                    matches!(&answer?.quotes[1], History::Quote {text,..} if text.contains("expired"))
                );
            } else {
                assert!(answer.is_err());
            }
            return Ok(());
        }
        let chat = HomeChat {
            home: &hub,
            store: &home,
            uid: 1,
            folder: "/home",
            roots,
        };
        let tools = WorkerTools {
            reason: Arc::new(|_, _, _| panic!("A status request called a provider")),
            tool: Arc::new(|_| panic!("Unexpected model tool")),
            execute: Arc::new(|_, _| panic!("Unexpected operation")),
        };
        assert!(!chat.answer_next(&owner, &tools).await?);
        let pending = queue.pending()?;
        assert_eq!(pending.len(), total);
        ticket = pending[0];
        if case == Scenario::Refusal {
            queue.cancel(pending[1])?;
            let peers = [peer];
            dst.personal_configure(
                &dst_id,
                serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
            )?;
            let (refused, served) = tokio::join!(
                queue.advance_chat(&owner, &[], &peers),
                worker.serve(local.clone(), None)
            );
            assert!(refused.is_err() && served.is_err());
            dst.personal_configure(
                &dst_id,
                serde_json::from_value(json!({"budget":{"dailyLimitMicros":1000}})).unwrap(),
            )?;
            let (stop, served) = tokio::join!(
                queue.advance_chat(&owner, &[], &peers),
                worker.serve(local, None)
            );
            served?;
            assert!(stop? == Some(pending[1]));
            assert_eq!(worker.status_reads(), 0);
            return Ok(());
        }
        if case == Scenario::Cancel {
            queue.cancel(ticket)?;
        } else {
            let peers = [peer];
            let (step, served) = tokio::join!(
                queue.advance_chat(&owner, &[], &peers),
                worker.serve(local, None)
            );
            served?;
            assert!(step? == Some(ticket));
        }
        assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
        assert_eq!(worker.status_reads(), 0);
        if case == Scenario::LostRoute {
            // Restore only the queue, leaving the original assignment in
            // chat. Even the same valid hint cannot authorize replanning.
            drop(queue);
            std::fs::write(&file, initial).unwrap();
            let reopened =
                status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
            assert!(reopened.advance_chat(&owner, &[hint], &[]).await?.is_none());
            assert!(reopened.pending()?.is_empty());
            let a = hub.personal_get(&owner)?;
            assert!(a.extra["alfredChatV1"][0]["reply"]["Unknown"].is_object());
            return Ok(());
        }
    }
    drop((dst, hub));
    let hub = temp.reopen("home");
    let dst = temp.reopen("pc");
    let home = h.open(&roots.home);
    let worker_store = b.open(&signing_identity(&pc_key));
    let queue = status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
    let mut worker = status::Computer::new(&dst, &worker_store, &dst_id, target, from_pc, false);
    let (local, peer) = dial(&pc, &server, status::ALPN).await;
    let peers = [peer];
    let assert_retired = || -> Result<(), String> {
        let reopened =
            status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
        assert!(reopened.pending()?.is_empty() && reopened.completed()?.is_empty());
        let file =
            protected_fixture_path(&temp.0.join("home/saved-chats-v1/alfred-home-jobs-v1.json"));
        let ledger: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(ledger["entries"][0]["state"], "Retired");
        Ok(())
    };
    if case == Scenario::Reset {
        hub.personal_conversation_new(&owner)?;
        assert!(queue.advance_chat(&owner, &[], &peers).await?.is_none());
        assert_eq!(worker.status_reads(), 0);
        assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
        return assert_retired();
    }
    // Reopen with no inventory. Accepted work needs the held response,
    // fresh confirmation, actual read and acknowledgement. A stop needs two.
    let steps = if case == Scenario::Cancel { 2 } else { 4 };
    for i in 0..steps {
        assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
        if i + 1 == steps && case == Scenario::RemoveSender {
            assert_eq!(worker.status_reads(), 1);
            let now = now_ms();
            let mut p = phone_store.try_lock().unwrap();
            let mut w = worker_store.try_lock().unwrap();
            let mut s = home.try_lock().unwrap();
            p.with_replica(1, "/phone", roots, Site::Phone, |phone| {
                let notice = phone.removal_request(Target::Computer(agreement), &main)?;
                let leave = phone.accept_removal(notice, &main, now)?;
                w.with_replica(1, "/target", roots, target.site, |pc| {
                    pc.apply(leave.clone(), now)?;
                    let renewal = Renewal {
                        issued: now,
                        signatures: vec![
                            phone.attest(now, &main, now)?,
                            pc.attest(now, &pc_key, now)?,
                        ],
                    };
                    pc.renew(renewal.clone(), now)?;
                    phone.renew(renewal.clone(), now)?;
                    s.with_replica(1, "/home", roots, Site::Home, |roster| {
                        roster.apply(leave, now)?;
                        roster.renew(renewal, now)
                    })
                })
            })?;
            drop((s, w, p));
            assert!(queue.advance_chat(&owner, &[], &peers).await?.is_none());
            assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
            return assert_retired();
        }
        let (step, served) = tokio::join!(
            queue.advance_chat(&owner, &[], &peers),
            worker.serve(local.clone(), None)
        );
        served?;
        assert!(step? == Some(ticket));
    }
    assert_eq!(worker.status_reads(), usize::from(case != Scenario::Cancel));
    assert!(queue.advance_chat(&owner, &[], &peers).await?.is_none());
    assert!(queue.pending()?.is_empty());
    assert_eq!(queue.completed()?.len(), 1);
    assert!(hub.personal_get(&owner)?.costs.is_empty());
    drop(queue);
    drop((hub, home));
    let hub = temp.reopen("home");
    let home = h.open(&roots.home);
    let publisher = reads::Home {
        uid: 1,
        folder: "/home",
        roots,
        store: &home,
    };
    let reader = reads::Reader {
        local: phone,
        store: &phone_store,
    };
    let mut cursor = reads::CatchupCursor::open(phone, &owner, None)?;
    let (out, incoming) = dial(&mobile, &server, reads::ALPN).await;
    let (sent, read) = tokio::join!(
        publisher.deliver_catchup(incoming, &hub, &owner),
        reader.receive_catchup(out, &mut cursor, |rows| {
            let expected = if case == Scenario::Cancel { "The status check was stopped." } else { "The thread is idle." };
            assert!(matches!(rows, [History::Quote {role,..},History::Quote {text,..}] if role=="human" && text==expected));
            Ok(())
        })
    );
    assert_eq!(sent?, 2);
    assert_eq!(read?, 2);
    Ok(())
}
