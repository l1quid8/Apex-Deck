//! No advertised endpoint. The job and every answer cross an authenticated
//! loopback stream. The only operation reads the state of a disposable room.
use super::*;
use apex_host::{
    one_alfred::status::{Outcome, ResultStep, Ticket},
    test_support::{protected_fixture_path, seed_alfred_status_thread},
};

const THREAD: &str = "status-trial";

async fn step<F, G>(
    home: &status::Home<'_, F>,
    worker: &mut status::Computer<'_, G>,
    connections: &(Connection, Connection),
    ticket: Option<Ticket>,
) -> Result<ResultStep, String>
where
    F: FnMut(&mut Journal) -> Result<(), String>,
    G: FnMut(&mut Journal) -> Result<(), String>,
{
    let (out, incoming) = connections;
    let (progress, served) = tokio::join!(
        home.exchange(incoming.clone(), ticket),
        worker.serve(out.clone(), ticket.is_none().then_some(THREAD))
    );
    served?;
    progress
}

#[derive(PartialEq)]
enum Case {
    Restart,
    Cancel,
    Policy,
    Off,
    Restore,
    Unsigned,
}

async fn trial(case: Case) -> Result<(), String> {
    let (client, server) = tokio::join!(endpoint(), endpoint());
    let phone = new_key()?;
    let service_key = new_key()?;
    let link_key = new_key()?;
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&phone),
        phone_endpoint: [9; 32],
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
        Temp(std::env::temp_dir().join(format!("apex-status-{}", SecretKey::generate().public())));
    let (src, id) = temp.machine("source");
    let (dst, target) = temp.machine("home");
    seed_alfred_status_thread(&src, &id, THREAD)?;
    let ledger = |name: &str, file: &str| {
        protected_fixture_path(&temp.0.join(name).join("saved-chats-v1").join(file))
    };
    let local_path = ledger("source", "alfred-jobs-v1.json");
    let queue_path = ledger("home", "alfred-home-jobs-v1.json");
    let book = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&local_path).unwrap()).unwrap()
    };
    let request = [1; 16];
    let asked;
    let ticket;
    {
        let pc = pc_saved.open(&device.service);
        let home = home_saved.open(&roots.home);
        let path = Handoff::new(
            roots.alfred,
            agreement,
            device.service,
            roots.home,
            id.clone(),
            target.clone(),
            "api.openai.com".into(),
        )?;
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
        sent?;
        received?;
        let mut worker =
            status::Computer::new(&src, &pc, &id, service, key, true).unsigned_fixture();
        let queue = status::Home::open_with(
            &dst,
            &home,
            1,
            "/home",
            roots,
            server.secret_key(),
            true,
            apex_host::one_alfred::status::Admission::UnsignedFixture,
        )?;
        assert!(step(&queue, &mut worker, &(out, incoming), None)
            .await
            .is_err());
        assert!(!local_path.exists());
        let pair = dial(&client, &server, status::ALPN).await;
        let ResultStep::Offered(hint) = step(&queue, &mut worker, &pair, None).await? else {
            panic!("Missing local inventory");
        };
        asked = now_ms();
        let offers = &[hint];
        assert!(queue.enqueue([2; 16], offers, "another", asked)?.is_none());
        ticket = queue.enqueue(request, offers, THREAD, asked)?.unwrap();
        if case == Case::Unsigned {
            // Even under test-support the default queue and worker must
            // reject historical unsigned work before accepting or reading.
            let denial =
                status::Home::open(&dst, &home, 1, "/home", roots, server.secret_key(), false);
            assert_eq!(
                denial.err().as_deref(),
                Some("Missing signed Alfred status request")
            );
            drop(worker);
            let mut strict = status::Computer::new(&src, &pc, &id, service, key, false);
            let (sent, served) = tokio::join!(
                queue.exchange(pair.1.clone(), Some(ticket)),
                strict.handle(pair.0.clone())
            );
            assert!(sent.is_err());
            assert_eq!(
                served.err().as_deref(),
                Some("Missing signed Alfred status request")
            );
            assert_eq!(strict.status_reads(), 0);
            assert_eq!(book()["rows"], json!([]));
            return Ok(());
        }
        for _ in 0..5 {
            assert!(queue.enqueue(request, &[], THREAD, asked)? == Some(ticket));
        }
        if case == Case::Cancel {
            queue.cancel(&target, ticket)?;
            assert_eq!(book()["rows"], json!([]));
        } else {
            let before = std::fs::read(&local_path).unwrap();
            assert!(matches!(
                step(&queue, &mut worker, &pair, Some(ticket)).await?,
                ResultStep::Pending
            ));
            assert_eq!(book()["rows"][0]["phase"], "Accepted");
            if case == Case::Restore {
                // The home saw acceptance, but a restored target no longer
                // has a receipt. Even a valid older ledger must not rerun it.
                std::fs::write(&local_path, before).unwrap();
            }
        }
    }
    drop((src, dst));
    let pc = pc_saved.open(&device.service);
    let home = home_saved.open(&roots.home);
    let src = temp.reopen("source");
    let dst = temp.reopen("home");
    let mut worker = status::Computer::new(&src, &pc, &id, service, key, false).unsigned_fixture();
    let queue = status::Home::open_with(
        &dst,
        &home,
        1,
        "/home",
        roots,
        server.secret_key(),
        false,
        apex_host::one_alfred::status::Admission::UnsignedFixture,
    )?;
    assert!(queue.pending()? == [ticket]);
    let pair = dial(&client, &server, status::ALPN).await;
    if case == Case::Restore {
        assert_eq!(
            step(&queue, &mut worker, &pair, Some(ticket))
                .await
                .err()
                .as_deref(),
            Some("Unknown Alfred job")
        );
        assert_eq!(book()["rows"], json!([]));
        assert!(queue.pending()? == [ticket]);
        return Ok(());
    }
    if case == Case::Cancel {
        assert!(matches!(
            step(&queue, &mut worker, &pair, Some(ticket)).await?,
            ResultStep::Pending
        ));
        assert!(matches!(
            step(&queue, &mut worker, &pair, Some(ticket)).await?,
            ResultStep::Finished(Outcome::Stopped)
        ));
        assert!(queue.pending()?.is_empty());
        assert!(book()["rows"][0]["used"].is_null());
        return Ok(());
    }
    // On restart, a fresh signed confirmation is needed. Neither this
    // challenge nor the confirmation can start the operation.
    for phase in ["Held", "Accepted"] {
        assert!(matches!(
            step(&queue, &mut worker, &pair, Some(ticket)).await?,
            ResultStep::Pending
        ));
        assert_eq!(book()["rows"][0]["phase"], phase);
        assert!(book()["rows"][0]["used"].is_null());
    }
    let exhaust = || {
        src.personal_configure(
            &id,
            serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
        )
    };
    if case == Case::Policy {
        exhaust()?;
        assert_eq!(
            step(&queue, &mut worker, &pair, Some(ticket))
                .await
                .err()
                .as_deref(),
            Some("Alfred is unavailable for this status check")
        );
        assert_eq!(book()["rows"][0]["phase"], "Accepted");
        assert!(book()["rows"][0]["used"].is_null());
        return Ok(());
    }
    let accepted = std::fs::read(&queue_path).unwrap();
    assert!(matches!(
        step(&queue, &mut worker, &pair, Some(ticket)).await?,
        ResultStep::Pending
    ));
    let completed = book();
    assert_eq!(completed["rows"][0]["phase"]["Finished"]["Done"], "idle");
    assert_eq!(completed["rows"][0]["acknowledged"], false);
    if case == Case::Off {
        pc.try_lock()
            .unwrap()
            .with_replica(1, "/source", roots, service.site, |roster| roster.off())?;
        worker.retire()?;
        worker.retire()?;
        assert_eq!(book()["rows"], json!([]));
        assert_eq!(book()["off"], true);
        assert!(step(&queue, &mut worker, &pair, Some(ticket))
            .await
            .is_err());
        assert!(queue.pending()? == [ticket]);
        return Ok(());
    }
    // Rewind the home fixture before the signed result, then before the
    // final acknowledgement. Reconnect each time. No second attempt.
    std::fs::write(&queue_path, accepted).unwrap();
    let pair = dial(&client, &server, status::ALPN).await;
    assert!(matches!(
        step(&queue, &mut worker, &pair, Some(ticket)).await?,
        ResultStep::Pending
    ));
    assert_eq!(book(), completed);
    let saved = std::fs::read(&queue_path).unwrap();
    assert!(
        matches!(step(&queue,&mut worker,&pair,Some(ticket)).await?, ResultStep::Finished(Outcome::Done(state)) if state=="idle")
    );
    let acknowledged = book();
    assert_eq!(acknowledged["rows"][0]["acknowledged"], true);
    std::fs::write(&queue_path, saved).unwrap();
    exhaust()?;
    let pair = dial(&client, &server, status::ALPN).await;
    assert!(
        matches!(step(&queue,&mut worker,&pair,Some(ticket)).await?, ResultStep::Finished(Outcome::Done(state)) if state=="idle")
    );
    assert!(queue.pending()?.is_empty());
    assert_eq!(book(), acknowledged);
    assert_eq!(worker.status_reads(), 1);
    assert!(queue.completed()? == [(request, ticket)]);
    Ok(())
}

#[tokio::test]
async fn routed_status_recovers_held_work_and_retries_only_the_saved_result() -> Result<(), String>
{
    trial(Case::Restart).await
}

#[tokio::test]
async fn offline_stop_precedes_delivery_on_both_reopened_hosts() -> Result<(), String> {
    trial(Case::Cancel).await
}

#[tokio::test]
async fn resumed_status_rechecks_budget_and_off_retires_pending_results() -> Result<(), String> {
    trial(Case::Policy).await?;
    trial(Case::Off).await
}

#[tokio::test]
async fn restored_target_cannot_recreate_a_missing_acceptance_on_dispatch() -> Result<(), String> {
    trial(Case::Restore).await
}

#[tokio::test]
async fn signed_endpoints_refuse_an_unsigned_ledger_and_wire_request() -> Result<(), String> {
    trial(Case::Unsigned).await
}
