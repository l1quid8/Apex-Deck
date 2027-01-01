//! Two computers, a separate home and a phone. The sender has no copy of
//! the requested thread. Only the target can read it.
use super::*;
use apex_host::{
    one_alfred::handoff::{exchange_page, HomeChat, ReplyProvider, ReplyStep},
    personal_worker::{ReasonOut, WorkerTools},
    test_support::{protected_fixture_path, seed_alfred_status_thread},
};
use apex_provenance::alfred_membership::roster::Target;
use status::{Progress, Resolution};

const THREAD: &str = "target-only";

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Launch,
    StopRunning,
    StopAndReset,
    PollBatch,
    LateStop,
    RestartRunning,
    ChangeWorker,
    StopOffline,
    Restart,
    RemoveSender,
    Cancel,
    ServiceStop,
    Reset,
    Ordinary,
    Expire,
    LostRoute,
    OtherAssistant,
    Refusal,
    Ambiguous,
    MissingFirst,
    ManyMissing,
    ResetSearch,
    DeniedCopy,
    Automatic,
    BeforeBody,
    Future,
}

#[tokio::test]
async fn routed_chat_survives_restart_and_delivers_one_saved_answer_to_the_phone(
) -> Result<(), String> {
    exercise_signed(Scenario::Restart).await
}

#[tokio::test]
async fn a_running_service_saves_an_offline_stop_and_sends_it_on_reconnect() {
    timeout(WAIT * 6, exercise_signed(Scenario::ServiceStop))
        .await
        .unwrap()
        .unwrap();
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

#[tokio::test]
async fn ambiguous_thread_on_two_computers_never_runs() -> Result<(), String> {
    exercise_signed(Scenario::Ambiguous).await
}

#[tokio::test]
async fn missing_thread_cannot_starve_a_later_signed_search() -> Result<(), String> {
    exercise_signed(Scenario::MissingFirst).await
}

#[tokio::test]
async fn several_passes_skip_unmatched_requests_and_stop_after_the_last_ack() -> Result<(), String>
{
    exercise_signed(Scenario::ManyMissing).await
}

#[tokio::test]
async fn reset_after_one_search_response_drops_the_whole_assignment() -> Result<(), String> {
    exercise_signed(Scenario::ResetSearch).await
}

#[tokio::test]
async fn an_out_of_budget_copy_cannot_block_an_eligible_thread() -> Result<(), String> {
    exercise_signed(Scenario::DeniedCopy).await
}

#[tokio::test]
async fn a_future_dated_status_is_deferred_not_idle() -> Result<(), String> {
    exercise_signed(Scenario::Future).await
}

#[tokio::test]
async fn automatic_pass_discovers_runs_and_acknowledges_once_without_target_selection(
) -> Result<(), String> {
    exercise_signed(Scenario::Automatic).await
}

#[tokio::test]
async fn signed_status_finishing_before_body_does_not_lose_a_shared_question() -> Result<(), String>
{
    timeout(WAIT * 6, exercise_signed(Scenario::BeforeBody))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_runs_only_on_the_selected_computer_with_no_windows() -> Result<(), String> {
    exercise_signed(Scenario::Launch).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_stops_a_live_turn_and_an_offline_request() -> Result<(), String> {
    exercise_signed(Scenario::StopRunning).await?;
    exercise_signed(Scenario::StopOffline).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_reopening_an_attempted_job_never_runs_it_twice() -> Result<(), String> {
    exercise_signed(Scenario::RestartRunning).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_pending_stop_survives_conversation_reset() -> Result<(), String> {
    exercise_signed(Scenario::StopAndReset).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_polls_each_running_turn_before_sleeping() -> Result<(), String> {
    exercise_signed(Scenario::PollBatch).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_start_late_stop_rechecks_access_before_releasing_a_result() -> Result<(), String> {
    exercise_signed(Scenario::LateStop).await
}

#[tokio::test]
async fn signed_start_never_adopts_another_worker_under_the_same_id() -> Result<(), String> {
    exercise_signed(Scenario::ChangeWorker).await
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
    use apex_host::test_support::{alfred_worker_threads, seed_alfred_worker};
    let start = matches!(
        case,
        Scenario::Launch
            | Scenario::StopRunning
            | Scenario::StopAndReset
            | Scenario::PollBatch
            | Scenario::LateStop
            | Scenario::RestartRunning
            | Scenario::ChangeWorker
            | Scenario::StopOffline
    );
    let listener = if matches!(
        case,
        Scenario::StopRunning
            | Scenario::RestartRunning
            | Scenario::StopAndReset
            | Scenario::PollBatch
    ) {
        Some(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap())
    } else {
        None
    };
    if start {
        let backend = match &listener {
            Some(server) => {
                json!({"kind":"open_ai_compatible","base_url":format!("http://{}/v1",server.local_addr().unwrap()),"model":"held"})
            }
            None => json!({"kind":"scripted","lines":["Headless answer."]}),
        };
        seed_alfred_worker(&dst, &dst_id, backend)?;
    }
    if matches!(case, Scenario::Ambiguous | Scenario::DeniedCopy) {
        seed_alfred_status_thread(&src, &src_id, THREAD)?;
    }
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
    let create_other = || -> Result<String, String> {
        Ok(hub.personal_create(serde_json::from_value(json!({
            "name":"Other", "folder":temp.0.join("home/other"), "style":"",
            "profile":{"id":"p","display_name":"Provider","backend":{"kind":"agent","tool":"codex"},"access":"ask"}
        })).unwrap())?.id)
    };
    let worker_owner = if case == Scenario::OtherAssistant {
        create_other()?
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
            // Keep both connection owners alive through the peer's FIN
            // acknowledgement, including on a multi-thread runtime.
            let (sent, received) = tokio::join!(
                local.send(out.clone(), service, key, NEXT),
                remote.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
            );
            sent.map_err(|why| format!("Initial contributor send failed: {why}"))?;
            received.map_err(|why| format!("Initial home receive failed: {why}"))?;
        }
        let missing = match case {
            Scenario::MissingFirst => 1,
            Scenario::ManyMissing => 2 * DRAIN_LIMIT - 4,
            _ => 0,
        };
        let mut question = None;
        message = source_store.try_lock().unwrap().with_replica(
            1,
            "/source",
            roots,
            author.site,
            |r| {
                for _ in 0..missing {
                    let first = send_path.fixture_status(&src, r.head(), "nonexistent")?;
                    send_path.queue_message(&src, r, sign(&mac_key, &first)?)?;
                }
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
                if start {
                    let target = apex_host::one_alfred::status::ThreadTarget::local(
                        &dst,
                        &dst_id,
                        "w",
                        vec!["coder".into()],
                    )?;
                    doc = send_path.start_thread_document(
                        &src,
                        r.head(),
                        target,
                        "Check the build",
                    )?;
                    let mut bad = doc.clone();
                    bad["kind"] = json!("alfred.chat.send.v1");
                    bad["button"] = json!("Send");
                    assert!(send_path
                        .queue_message(&src, r, sign(&mac_key, &bad)?)
                        .is_err());
                }
                if case == Scenario::Ordinary {
                    doc["kind"] = json!("alfred.chat.send.v1");
                    doc["button"] = json!("Send");
                }
                if case == Scenario::Future {
                    for field in ["issued", "expires"] {
                        doc[field] = json!(doc[field].as_u64().unwrap() + 240_000);
                    }
                }
                if case == Scenario::Expire {
                    for field in ["issued", "expires"] {
                        doc[field] = json!(doc[field].as_u64().unwrap() - 86_400_000);
                    }
                }
                let key = send_path.queue_message(&src, r, sign(&mac_key, &doc)?)?;
                if case == Scenario::PollBatch {
                    let second = send_path.start_thread_document(
                        &src,
                        r.head(),
                        serde_json::from_value(doc["start"].clone()).unwrap(),
                        "Check another build",
                    )?;
                    send_path.queue_message(&src, r, sign(&mac_key, &second)?)?;
                }
                if case == Scenario::Refusal {
                    let second = send_path.fixture_status(&src, r.head(), THREAD)?;
                    send_path.queue_message(&src, r, sign(&mac_key, &second)?)?;
                }
                if case == Scenario::BeforeBody {
                    let plain = send_path.fixture_message(&src, r.head(), "What is a comet?")?;
                    question = Some(send_path.queue_message(&src, r, sign(&mac_key, &plain)?)?);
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
        let total = 1
            + missing
            + usize::from(
                matches!(case, Scenario::Refusal | Scenario::PollBatch) || question.is_some(),
            );
        for start in (0..total).step_by(DRAIN_LIMIT) {
            let (sent, received) = tokio::join!(
                source.drain(out.clone(), author, from_mac, false),
                remote.receive_batch(incoming.clone(), 1, "/home", roots, server.secret_key())
            );
            let expected = DRAIN_LIMIT.min(total - start);
            assert_eq!(
                sent.map_err(|why| format!("Queue send failed: {why}"))?,
                expected
            );
            assert_eq!(
                received.map_err(|why| format!("Queue receive failed: {why}"))?,
                expected
            );
        }
        let mut queue =
            status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), true)?;
        let file =
            protected_fixture_path(&temp.0.join("home/saved-chats-v1/alfred-home-jobs-v1.json"));
        let initial = std::fs::read(&file).unwrap();
        let reopened = std::sync::OnceLock::new();
        let mut worker = status::Computer::new(&dst, &worker_store, &dst_id, target, from_pc, true);
        // The replaced connections still look live but nobody serves them.
        let stale = if case == Scenario::Automatic {
            Some((
                dial(&mac, &server, status::ALPN).await,
                dial(&pc, &server, status::ALPN).await,
            ))
        } else {
            None
        };
        let (local, peer) = dial(&pc, &server, status::ALPN).await;
        // Neither endpoint is told the thread name or which machine has it.
        let mut sender =
            status::Computer::new(&src, &source_store, &src_id, author, from_mac, true);
        let (other, origin) = dial(&mac, &server, status::ALPN).await;
        let all = [origin.clone(), peer.clone(), peer.clone()];
        if start {
            // The home saves the exact target while it is offline. No
            // discovery or live connection to the sender is required.
            assert_eq!(queue.step(&owner, &[]).await?, Progress::WaitingForComputer);
            if case == Scenario::PollBatch {
                let server = listener.as_ref().unwrap();
                let tickets = queue.pending()?;
                assert_eq!(tickets.len(), 2);
                tokio::select! {
                    result = queue.run_ready(&owner, &all[1..2]) => assert_eq!(result?, Progress::Running),
                    result = worker.serve_connection(local.clone()) => panic!("Worker ended early: {result:?}"),
                }
                assert_eq!(alfred_worker_threads(&dst)?.len(), 2);
                let _first = timeout(WAIT, server.accept()).await.unwrap().unwrap();
                let _second = timeout(WAIT, server.accept()).await.unwrap().unwrap();
                // The first worker is still live. Refuse the next exchange
                // and verify the home keeps its polling timer armed.
                let (progress, served) = timeout(WAIT * 2, async {
                    tokio::join!(queue.run_ready(&owner, &all[1..2]), async {
                        worker.handle(local.clone()).await?;
                        let (mut output, _input) =
                            local.accept_bi().await.map_err(|e| e.to_string())?;
                        output.reset(1u32.into()).map_err(|e| e.to_string())
                    })
                })
                .await
                .unwrap();
                served?;
                assert_eq!(progress?, Progress::Running);
                // The previous round visited the second ticket last. Stop
                // must jump ahead of a fresh poll for the first one.
                queue.cancel(&owner, tickets[1])?;
                let (progress, handled) =
                    tokio::join!(queue.step(&owner, &all[1..2]), worker.handle(local.clone()));
                handled?;
                assert!(matches!(progress?, Progress::Running | Progress::Advanced));
                let receipts =
                    protected_fixture_path(&temp.0.join("pc/saved-chats-v1/alfred-jobs-v1.json"));
                let book: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(receipts).unwrap()).unwrap();
                assert_eq!(book["rows"][0]["phase"], "Attempted");
                assert!(
                    book["rows"][1]["phase"] == "Stopping"
                        || book["rows"][1]["phase"]["Finished"] == "Stopped"
                );
                return Ok(());
            }
            let ticket = queue.pending()?[0];
            assert!(queue.cancel("another-alfred", ticket).is_err());
            if case == Scenario::StopOffline {
                queue.cancel(&owner, ticket)?;
            }
            let mut held = None;
            let mut predecessor = None;
            let mut accepted = None;
            for pass in 0..15 {
                let (progress, handled) =
                    tokio::join!(queue.step(&owner, &all[1..2]), worker.handle(local.clone()));
                if case == Scenario::ChangeWorker && pass == 1 {
                    assert_eq!(handled.unwrap_err(), "Changed Alfred worker or project");
                    assert!(progress.is_err());
                    assert!(alfred_worker_threads(&dst)?.is_empty());
                    return Ok(());
                }
                let progress = match (progress, handled) {
                    (Ok(step), Ok(())) => step,
                    (home, computer) => {
                        return Err(format!(
                            "Thread step {pass} failed, home {home:?}, computer {computer:?}"
                        ))
                    }
                };
                if pass == 0 && matches!(case, Scenario::LateStop | Scenario::StopAndReset) {
                    accepted = Some(std::fs::read(&file).unwrap());
                } else if case == Scenario::LateStop && progress == Progress::Advanced {
                    // The target finished but the home lost the result.
                    // A later Stop cannot serve as a fresh project grant.
                    std::fs::write(&file, accepted.take().unwrap()).unwrap();
                    queue.cancel(&owner, ticket)?;
                    seed_alfred_worker(
                        &dst,
                        &dst_id,
                        json!({"kind":"scripted","lines":["Replacement"]}),
                    )?;
                    let (home, served) =
                        tokio::join!(queue.step(&owner, &all[1..2]), worker.handle(local.clone()));
                    assert_eq!(served.unwrap_err(), "Changed Alfred worker or project");
                    assert!(home.is_err());
                    assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
                    return Ok(());
                }
                if case == Scenario::ChangeWorker && pass == 0 {
                    seed_alfred_worker(
                        &dst,
                        &dst_id,
                        json!({"kind":"scripted","lines":["Replacement"]}),
                    )?;
                }
                if pass == 0 && case == Scenario::Launch {
                    // Restart after acceptance requires a fresh confirmation.
                    worker =
                        status::Computer::new(&dst, &worker_store, &dst_id, target, from_pc, false);
                }
                if progress == Progress::Running {
                    if let Some(server) = &listener {
                        if held.is_none() {
                            held = Some(
                                timeout(WAIT, server.accept())
                                    .await
                                    .map_err(|_| "No worker request")?
                                    .unwrap(),
                            );
                            if case == Scenario::RestartRunning {
                                // Reopen the folder with a separate Host while
                                // keeping the old Host and its worker alive.
                                let replacement = status::Computer::new(
                                    reopened.get_or_init(|| temp.reopen("pc")),
                                    &worker_store,
                                    &dst_id,
                                    target,
                                    from_pc,
                                    false,
                                );
                                predecessor = Some(std::mem::replace(&mut worker, replacement));
                            } else {
                                if case == Scenario::StopAndReset {
                                    // A restored home may not remember dispatch.
                                    std::fs::write(&file, accepted.take().unwrap()).unwrap();
                                }
                                queue.cancel(&owner, ticket)?;
                                if case == Scenario::StopAndReset {
                                    hub.personal_conversation_new(&owner)?;
                                    assert_eq!(
                                        queue.step(&owner, &[]).await?,
                                        Progress::WaitingForComputer
                                    );
                                }
                            }
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                if queue.pending()?.is_empty() {
                    break;
                }
            }
            assert!(queue.pending()?.is_empty());
            assert_eq!(queue.step(&owner, &[]).await?, Progress::Idle);
            let result = exchange_page(&hub, &owner, message, |_, _| Ok(()));
            let threads = alfred_worker_threads(&dst)?;
            assert_eq!(threads.len(), usize::from(case != Scenario::StopOffline));
            assert!(alfred_worker_threads(&src)?.is_empty());
            assert!(alfred_worker_threads(&hub)?.is_empty());
            if matches!(case, Scenario::RestartRunning | Scenario::StopAndReset) {
                assert!(result.is_err());
                let saved = hub.personal_get(&owner)?;
                assert!(saved.extra["alfredChatV1"][0]["reply"]["Unknown"].is_object());
                assert_eq!(threads[0].client_messages.len(), 1);
                // The original provider connection closes on retirement.
                // No replacement request may be waiting on the listener.
                let (mut stream, _) = held.unwrap();
                let closed = timeout(WAIT, tokio::io::copy(&mut stream, &mut tokio::io::sink()))
                    .await
                    .expect("orphaned worker after restart");
                assert!(
                    closed.is_ok()
                        || closed.unwrap_err().kind() == std::io::ErrorKind::ConnectionReset
                );
                let server = listener.unwrap().into_std().unwrap();
                assert!(
                    matches!(server.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
                );
                drop(predecessor);
                return Ok(());
            }
            let History::Quote { text, .. } = &result?.quotes[1] else {
                panic!("missing answer")
            };
            if case == Scenario::Launch {
                assert!(text.contains("finished"), "{text}");
                assert_eq!(threads[0].transcript[0].text, "Check the build");
                assert_eq!(threads[0].transcript[1].text, "Headless answer.");
                assert_eq!(threads[0].client_messages.len(), 1);
            } else {
                assert!(text.contains("stopped"), "{text}");
                if case == Scenario::StopRunning {
                    assert!(held.is_some());
                }
            }
            return Ok(());
        }
        if matches!(case, Scenario::Ordinary | Scenario::Expire) {
            assert_eq!(queue.step(&owner, &all).await?, Progress::Idle);
            assert!(queue.pending()?.is_empty());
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
        if case == Scenario::Future {
            assert_eq!(queue.step(&owner, &all).await?, Progress::Deferred);
            assert!(queue.pending()?.is_empty());
            return Ok(());
        }
        if case == Scenario::OtherAssistant {
            // An unrelated computer is offline. Its import belongs only
            // to the other assistant, so this search can still finish.
            let (step, checked) = tokio::join!(queue.step(&owner, &all[..1]), sender.handle(other));
            checked?;
            assert_eq!(step?, Progress::Searched(Resolution::NoMatch));
            assert!(queue.pending()?.is_empty());
            return Ok(());
        }
        if case == Scenario::DeniedCopy {
            src.personal_configure(
                &src_id,
                serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
            )?;
        }
        // Duplicate connections to the right target do not constitute the
        // whole list. No search or assignment until both are reachable.
        assert_eq!(
            queue.step(&owner, &all[1..]).await?,
            Progress::WaitingForComputer
        );
        assert!(queue.pending()?.is_empty());
        if let Some(question) = question {
            // The status result changes this assistant's revision between
            // the provider's header and body checks, but is never context.
            hub.personal_configure(
                &owner,
                serde_json::from_value(
                    json!({"budget":{"dailyLimitMicros":1000,"unknownCostOk":true}}),
                )
                .unwrap(),
            )?;
            let chat = HomeChat {
                home: &hub,
                store: &home,
                uid: 1,
                folder: "/home",
                roots,
            };
            let demand = Arc::new(tokio::sync::Notify::new());
            let provider = ReplyProvider::Fixture {
                before_body: Some(demand.clone()),
                tools: WorkerTools {
                    reason: Arc::new(|_, request, _| {
                        assert_eq!(request.turns[0].content, "What is a comet?");
                        assert!(!request.system.contains("The thread is idle."));
                        Box::pin(async {
                            Ok(ReasonOut {
                                cost_micros: Some(43),
                                ..ReasonOut::text("Ice and dust.")
                            })
                        })
                    }),
                    tool: Arc::new(|_| panic!("Unexpected model tool")),
                    execute: Arc::new(|_, _| panic!("Unexpected operation")),
                },
            };
            let checks = std::cell::Cell::new(0);
            let mut reply = Box::pin(chat.advance(&owner, &provider, || {
                checks.set(checks.get() + 1);
                true
            }));
            // Wait for both admission checks. The fixture then waits on
            // demand while we run the real signed status exchange.
            tokio::select! {
                _ = &mut reply => panic!("Reply did not wait for the body"),
                _ = async { while checks.get() < 2 { tokio::task::yield_now().await; } } => {}
            }
            let claimed = hub.personal_get(&owner)?;
            assert!(claimed.extra["alfredChatV1"][1]["reply"]
                .get("Dispatching")
                .is_some());
            tokio::select! {
                result = queue.run_ready(&owner, &all) => assert_eq!(result?, Progress::Idle),
                result = sender.serve_connection(other) => panic!("Sender ended early: {result:?}"),
                result = worker.serve_connection(local) => panic!("Worker ended early: {result:?}"),
            }
            assert!(hub.personal_get(&owner)?.revision > claimed.revision);
            let status = exchange_page(&hub, &owner, message, |_, _| Ok(()))?;
            assert!(
                matches!(&status.quotes[1], History::Quote {text,..} if text == "The thread is idle.")
            );
            demand.notify_one();
            assert!(matches!(reply.await?, ReplyStep::Published(id) if id == question));
            assert!(matches!(
                chat.advance(&owner, &provider, || true).await?,
                ReplyStep::Idle
            ));
            let costs = hub.personal_get(&owner)?.costs;
            assert_eq!(costs.len(), 1);
            assert_eq!(costs[0].micros, Some(43));
            return Ok(());
        }
        if case == Scenario::Automatic || missing > 0 {
            // Neither side is told how many requests it will receive. Only
            // the computer with the matching room can read its status.
            let progress = tokio::select! {
                result = async {
                    if let Some(((_, old_mac), (_, old_pc))) = &stale {
                        tokio::time::sleep(WAIT + std::time::Duration::from_millis(150)).await;
                        let peers = [old_mac.clone(), origin, old_pc.clone(), peer];
                        queue.run_ready(&owner, &peers).await
                    } else {
                        if case == Scenario::ManyMissing {
                            // Discovery, accept, dispatch and acknowledgement
                            // finish the second pass. No restart challenge.
                            for _ in 0..2 {
                                assert_eq!(queue.run_ready(&owner, &all).await?, Progress::Yielded);
                            }
                        }
                        queue.run_ready(&owner, &all).await
                    }
                } => result?,
                result = sender.serve_connection(other) => panic!("Sender ended early: {result:?}"),
                result = worker.serve_connection(local) => panic!("Worker ended early: {result:?}"),
            };
            let offline = if missing > 0 {
                assert_eq!(progress, Progress::Searched(Resolution::NoMatch));
                Progress::WaitingForComputer
            } else {
                assert_eq!(progress, Progress::Idle);
                Progress::Idle
            };
            assert_eq!(worker.status_reads(), 1);
            assert_eq!(sender.status_reads(), 0);
            assert!(queue.pending()?.is_empty());
            assert_eq!(queue.completed()?.len(), 1);
            assert_eq!(queue.run_ready(&owner, &[]).await?, offline);
            let answer = exchange_page(&hub, &owner, message, |_, _| Ok(()))?;
            assert!(
                matches!(&answer.quotes[1], History::Quote {text,..} if text == "The thread is idle.")
            );
            return Ok(());
        }
        if case == Scenario::ResetSearch {
            let (step, served) = tokio::join!(queue.step(&owner, &all), async {
                worker.handle(local.clone()).await?;
                hub.personal_conversation_new(&owner)?;
                // The home may reset the other stream before it opens.
                let _ = sender.handle(other.clone()).await;
                Ok::<_, String>(())
            });
            served?;
            assert!(step.is_err());
            assert!(queue.pending()?.is_empty());
            assert_eq!(worker.status_reads(), 0);
            return Ok(());
        }
        for i in 0..total {
            if i == 1 && case == Scenario::Refusal {
                // Only the first signed question was assigned. The second
                // needs a distinct search, even for an identical thread.
                assert_eq!(queue.pending()?.len(), 1);
                drop(queue);
                queue =
                    status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
            }
            let (step, served, checked) = tokio::join!(
                queue.step(&owner, &all),
                worker.handle(local.clone()),
                sender.handle(other.clone())
            );
            served?;
            checked?;
            assert_eq!(worker.status_reads() + sender.status_reads(), 0);
            match case {
                Scenario::Ambiguous => {
                    assert_eq!(step?, Progress::Searched(Resolution::Ambiguous));
                    assert!(queue.pending()?.is_empty());
                    return Ok(());
                }
                _ => assert_eq!(step?, Progress::Searched(Resolution::Assigned)),
            }
        }
        assert_eq!(
            queue.step(&owner, &all[..1]).await?,
            Progress::WaitingForComputer
        );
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
            queue.cancel(&owner, pending[1])?;
            let peers = [peer];
            dst.personal_configure(
                &dst_id,
                serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
            )?;
            let (refused, served) =
                tokio::join!(queue.step(&owner, &peers), worker.handle(local.clone()));
            assert!(refused.is_err() && served.is_err());
            dst.personal_configure(
                &dst_id,
                serde_json::from_value(json!({"budget":{"dailyLimitMicros":1000}})).unwrap(),
            )?;
            let (stop, served) = tokio::join!(queue.step(&owner, &peers), worker.handle(local));
            served?;
            assert_eq!(stop?, Progress::Advanced);
            let ledger: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert!(ledger["entries"][1]["state"]["Finished"]["report"]["result"] == "Stopped");
            assert_eq!(worker.status_reads(), 0);
            return Ok(());
        }
        if case == Scenario::ServiceStop {
            use service::Event;
            use tokio::sync::{mpsc, watch};

            drop(queue);
            let other_id = create_other()?;
            let foreign =
                service::Home::open(HomeChat { ..chat }, &other_id, server.secret_key(), false)?;
            let before = std::fs::read(&file).unwrap();
            assert!(foreign.stops().cancel(ticket).is_err());
            assert_eq!(std::fs::read(&file).unwrap(), before);
            drop(foreign);
            let mut running = service::Home::open(chat, &owner, server.secret_key(), false)?;
            let stops = running.stops();
            let (wake, sessions) = watch::channel(vec![]);
            let (tx, mut events) = mpsc::unbounded_channel();
            let delivered = Event::Delivered {
                readers: 0,
                rows: 0,
            };
            let control = async {
                assert_eq!(events.recv().await.unwrap(), Event::Received(0));
                for i in 0..2 {
                    assert_eq!(
                        events.recv().await.unwrap(),
                        Event::Routing(Progress::WaitingForComputer)
                    );
                    assert_eq!(events.recv().await.unwrap(), delivered);
                    if i == 0 {
                        let now = now_ms();
                        hub.maintenance.try_begin(
                            "upgrade".into(),
                            now + 30_000,
                            now,
                            || Ok(()),
                        )?;
                        assert!(stops.cancel(ticket).is_err());
                        hub.maintenance.cancel("upgrade")?;
                        stops.cancel(ticket)?;
                    }
                }
                wake.send_replace(vec![peer]);
                assert_eq!(events.recv().await.unwrap(), Event::Received(0));
                // Initial publication is independent of the computer's reply.
                let first = events.recv().await.unwrap();
                let routed = if first == delivered {
                    events.recv().await.unwrap()
                } else {
                    first
                };
                assert_eq!(routed, Event::Routing(Progress::Idle));
                assert_eq!(events.recv().await.unwrap(), delivered);
                drop(wake);
                Ok::<_, String>(())
            };
            tokio::select! {
                result = async { tokio::try_join!(running.run_fixture(sessions, &tools, |e| tx.send(e).unwrap()), control) } => { result?; },
                result = worker.serve_connection(local) => panic!("Unexpected worker exit {result:?}"),
            }
            assert_eq!(worker.status_reads(), 0);
            let answer = exchange_page(&hub, &owner, message, |_, _| Ok(()))?;
            assert!(
                matches!(&answer.quotes[1], History::Quote {text, ..} if text == "The status check was stopped.")
            );
            return Ok(());
        }
        if case == Scenario::Cancel {
            queue.cancel(&owner, ticket)?;
        } else {
            let peers = [peer];
            let (step, served) = tokio::join!(queue.step(&owner, &peers), worker.handle(local));
            served?;
            assert_eq!(step?, Progress::Advanced);
        }
        assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
        assert_eq!(worker.status_reads(), 0);
        if case == Scenario::LostRoute {
            // Restore only the queue, leaving the original assignment in
            // chat. Even the same valid hint cannot authorize replanning.
            drop(queue);
            std::fs::write(&file, initial).unwrap();
            let mut reopened =
                status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
            assert_eq!(reopened.step(&owner, &all).await?, Progress::Idle);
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
    let mut queue = status::Home::open(&hub, &home, 1, "/home", roots, server.secret_key(), false)?;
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
        assert_eq!(queue.step(&owner, &peers).await?, Progress::Idle);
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
            assert_eq!(queue.step(&owner, &peers).await?, Progress::Idle);
            assert!(exchange_page(&hub, &owner, message, |_, _| Ok(())).is_err());
            return assert_retired();
        }
        let (step, served) = tokio::join!(queue.step(&owner, &peers), worker.handle(local.clone()));
        served?;
        assert_eq!(step?, Progress::Advanced);
    }
    assert_eq!(worker.status_reads(), usize::from(case != Scenario::Cancel));
    assert_eq!(queue.step(&owner, &peers).await?, Progress::Idle);
    assert!(queue.pending()?.is_empty());
    let completed = queue.completed()?;
    assert_eq!(completed.len(), 1);
    assert!(completed[0].1 == ticket);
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
    let (out, incoming) = dial(&mobile, &server, reads::ALPN).await;
    let (sent, read) = tokio::join!(
        publisher.deliver_catchup(incoming, &hub, &owner),
        reader.receive_catchup(out, &owner, |rows| {
            let expected = if case == Scenario::Cancel { "The status check was stopped." } else { "The thread is idle." };
            assert!(matches!(rows, [History::Quote {role,..},History::Quote {text,..}] if role=="human" && text==expected));
            Ok(())
        })
    );
    assert_eq!(sent?, 2);
    assert_eq!(read?, 2);
    Ok(())
}
