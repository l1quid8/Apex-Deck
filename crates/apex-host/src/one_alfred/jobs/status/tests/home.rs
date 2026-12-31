use super::super::queue::{Home, QUEUE};
use super::*;

fn reconnect(
    session: &mut Session<'_, '_>,
    keys: &Trial<'_>,
    run: impl FnOnce(&mut Session<'_, '_>) -> Result<(), String>,
) -> Result<(), String> {
    let binding = [8; 32];
    let pending = session.home.start_link(session.home_peer, binding, NOW)?;
    let (answer, computer_link) = session.computer.answer_link(
        session.computer_peer,
        binding,
        pending.challenge(),
        keys.service,
        keys.link,
        NOW,
    )?;
    let home_link = session.home.finish_link(pending, answer, NOW)?;
    run(&mut Session {
        home: session.home,
        computer: session.computer,
        home_link: &home_link,
        computer_link: &computer_link,
        home_peer: session.home_peer,
        computer_peer: session.computer_peer,
        binding,
    })
}

#[tokio::test]
async fn sleeping_route_is_sticky_across_reconnect_restart_and_lost_receipt() -> Result<(), String>
{
    trial("home-status", |host, id, session, keys, _, _| {
        assert!(Home::open(keys.hub, session.home, keys.home, false).is_err());
        assert!(Home::open(keys.hub, session.home, keys.service, true).is_err());
        assert!(Worker::open(host, id, keys.home, session, true, NOW).is_err());
        let home = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let mut offer = worker.offer(session, THREAD, NOW)?;
        offer.machine.awake = false;
        let request = [1; 16];
        let ticket = home
            .enqueue(session.home, request, &[offer], THREAD, NOW, NOW)?
            .unwrap();
        assert!(worker.target.book.rows.is_empty());
        assert!(home
            .enqueue(session.home, request, &[], "different", NOW, NOW)
            .is_err());
        assert!(home
            .enqueue(session.home, request, &[], THREAD, NOW - 1, NOW)
            .is_err());
        session.binding[0] ^= 1;
        assert!(home.advance(ticket, &mut worker, session, NOW).is_err());
        assert!(worker.target.book.rows.is_empty());

        reconnect(session, &keys, |session| {
            let queue = Home::open(keys.hub, session.home, keys.home, false)?;
            for _ in 0..5 {
                assert!(
                    queue.enqueue(session.home, request, &[], THREAD, NOW, NOW)? == Some(ticket)
                );
            }
            assert!(queue.pending(session.home, NOW)? == [ticket]);
            assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
            assert_eq!(worker.target.book.rows[0].phase, Phase::Accepted);

            let mut reboot = Worker::open(host, id, keys.service, session, false, NOW)?;
            assert_eq!(reboot.target.book.rows[0].phase, Phase::Held);
            assert_eq!(queue.advance(ticket, &mut reboot, session, NOW)?, None);
            assert_eq!(reboot.target.book.rows[0].phase, Phase::Accepted);
            let path = keys.hub.store().root().join(QUEUE);
            let accepted = authority_file::read(&path).unwrap();
            assert_eq!(queue.advance(ticket, &mut reboot, session, NOW)?, None);
            let received = authority_file::read(&path).unwrap();
            let result = Outcome::Done("idle".into());
            assert_eq!(
                reboot.target.book.rows[0].phase,
                Phase::Finished(result.clone())
            );
            assert!(!reboot.target.book.rows[0].acknowledged);

            // Restore the state just before saving the result. The target must
            // replay its signed answer, not perform another read.
            authority_file::write(&path, &accepted).unwrap();
            let queue = Home::open(keys.hub, session.home, keys.home, false)?;
            assert_eq!(queue.advance(ticket, &mut reboot, session, NOW)?, None);
            assert_eq!(authority_file::read(&path).unwrap(), received);
            assert_eq!(
                queue.advance(ticket, &mut reboot, session, NOW)?,
                Some(result.clone())
            );
            assert!(reboot.target.book.rows[0].acknowledged);

            // Simulate losing the reply to the receipt. A fresh target and
            // home must agree on the exact same result and acknowledgement.
            authority_file::write(&path, &received).unwrap();
            let mut worker = Worker::open(host, id, keys.service, session, false, NOW)?;
            let queue = Home::open(keys.hub, session.home, keys.home, false)?;
            assert!(queue.pending(session.home, NOW)? == [ticket]);
            assert_eq!(
                queue.advance(ticket, &mut worker, session, NOW)?,
                Some(result.clone())
            );
            assert!(queue.pending(session.home, NOW)?.is_empty());
            assert_eq!(worker.target.book.rows.len(), 1);
            assert!(worker.target.book.rows[0].acknowledged);

            // A backup predating completion cannot turn a completed read
            // into a successful cancellation.
            authority_file::write(&path, &accepted).unwrap();
            queue.cancel(ticket)?;
            assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
            assert_eq!(
                queue.advance(ticket, &mut worker, session, NOW)?,
                Some(result)
            );
            Ok(())
        })
    })
}

#[tokio::test]
async fn restored_queue_recovers_acknowledged_result_on_cancel_and_expiry() -> Result<(), String> {
    trial("home-queued-backup", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let offer = worker.offer(session, THREAD, NOW)?;
        let ticket = queue
            .enqueue(session.home, [1; 16], &[offer], THREAD, NOW - DAY + 1, NOW)?
            .unwrap();
        let path = keys.hub.store().root().join(QUEUE);
        let queued = authority_file::read(&path).unwrap();

        // A second handle can deliver the job while the original is still open.
        let sender = Home::open(keys.hub, session.home, keys.home, false)?;
        let result = Outcome::Done("idle".into());
        assert_eq!(sender.advance(ticket, &mut worker, session, NOW)?, None);
        assert_eq!(sender.advance(ticket, &mut worker, session, NOW)?, None);
        assert_eq!(
            sender.advance(ticket, &mut worker, session, NOW)?,
            Some(result.clone())
        );
        assert!(worker.target.book.rows[0].acknowledged);
        let completed = worker.target.book.clone();

        for now in [NOW, NOW + 1] {
            authority_file::write(&path, &queued).unwrap();
            if now == NOW {
                queue.cancel(ticket)?;
            }
            assert!(queue.pending(session.home, now)? == [ticket]);
            let restored = Home::open(keys.hub, session.home, keys.home, false)?;
            assert_eq!(restored.advance(ticket, &mut worker, session, now)?, None);
            assert!(restored.pending(session.home, now)? == [ticket]);
            assert_eq!(
                restored.advance(ticket, &mut worker, session, now)?,
                Some(result.clone())
            );
            assert!(restored.pending(session.home, now)?.is_empty());
            assert!(worker.target.book == completed);
        }
        Ok(())
    })
}

#[tokio::test]
async fn stops_cover_unsent_uncertain_and_accepted_work_across_restart() -> Result<(), String> {
    trial("home-cancel", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let offer = worker.offer(session, THREAD, NOW)?;
        let mut enqueue = |id| {
            queue
                .enqueue(
                    session.home,
                    [id; 16],
                    std::slice::from_ref(&offer),
                    THREAD,
                    NOW,
                    NOW,
                )
                .map(Option::unwrap)
        };
        let unsent = enqueue(1)?;
        let sent = enqueue(2)?;
        let accepted = enqueue(3)?;
        queue.cancel(unsent)?;
        // The home persisted a send, but the target declined before saving.
        host.change_assistant(id, |a| {
            a.modes.read = ActionMode::Ask;
            Ok(())
        })?;
        assert!(queue.advance(sent, &mut worker, session, NOW).is_err());
        assert!(worker.target.book.rows.is_empty());
        queue.cancel(sent)?;
        assert!(queue.advance(sent, &mut worker, session, NOW).is_err());
        assert_eq!(
            worker.target.book.rows[0].phase,
            Phase::Finished(Outcome::Stopped)
        );
        host.change_assistant(id, |a| {
            a.modes.read = ActionMode::Auto;
            Ok(())
        })?;
        assert_eq!(queue.advance(accepted, &mut worker, session, NOW)?, None);
        queue.cancel(accepted)?;
        let queue = Home::open(keys.hub, session.home, keys.home, false)?;
        let mut worker = Worker::open(host, id, keys.service, session, false, NOW)?;
        assert!(queue.pending(session.home, NOW)? == [unsent, sent, accepted]);
        for ticket in [unsent, sent, accepted] {
            queue.cancel(ticket)?;
            assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
            assert_eq!(
                queue.advance(ticket, &mut worker, session, NOW)?,
                Some(Outcome::Stopped)
            );
        }
        assert!(queue.pending(session.home, NOW)?.is_empty());
        assert_eq!(worker.target.book.rows.len(), 3);
        assert!(worker.target.book.rows.iter().all(|r| r.used.is_none()
            && r.acknowledged
            && r.phase == Phase::Finished(Outcome::Stopped)));
        Ok(())
    })
}

#[tokio::test]
async fn interrupted_attempt_reports_unknown_and_removal_blocks_receipt() -> Result<(), String> {
    trial(
        "home-unknown",
        |host, id, session, keys, phone, phone_key| {
            let queue = Home::open(keys.hub, session.home, keys.home, true)?;
            let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
            let offer = worker.offer(session, THREAD, NOW)?;
            let ticket = queue
                .enqueue(session.home, [1; 16], &[offer], THREAD, NOW, NOW)?
                .unwrap();
            queue.advance(ticket, &mut worker, session, NOW)?;
            let path = keys.hub.store().root().join(QUEUE);
            let data: Value =
                serde_json::from_slice(&authority_file::read(&path).unwrap()).unwrap();
            let status: Status =
                serde_json::from_value(data["entries"][0]["status"].clone()).unwrap();
            worker.locked(session, THREAD, NOW, |target, local| {
                target.start(&status.job, local, NOW)
            })?;
            let mut worker = Worker::open(host, id, keys.service, session, false, NOW)?;
            assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
            assert_eq!(
                worker.target.book.rows[0].phase,
                Phase::Finished(Outcome::Unknown)
            );
            let saved = authority_file::read(&path).unwrap();
            let mut data: Value = serde_json::from_slice(&saved).unwrap();
            let report = &mut data["entries"][0]["state"]["Finished"]["report"];
            assert_eq!(report["result"], "Unknown");
            report["result"] = json!("Stopped");
            authority_file::write(&path, &serde_json::to_vec(&data).unwrap()).unwrap();
            assert!(Home::open(keys.hub, session.home, keys.home, false).is_err());
            assert!(queue.advance(ticket, &mut worker, session, NOW).is_err());
            authority_file::write(&path, &saved).unwrap();
            let target = phone.target(ticket.scope.machine).unwrap();
            session
                .home
                .observe(phone.removal_request(target, phone_key)?)?;
            assert!(queue.pending(session.home, NOW).is_err());
            assert!(queue.advance(ticket, &mut worker, session, NOW).is_err());
            assert!(!worker.target.book.rows[0].acknowledged);
            Ok(())
        },
    )
}

#[tokio::test]
async fn stale_and_ambiguous_routes_never_start_and_expiry_is_durable() -> Result<(), String> {
    trial("home-expiry", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let mut stale = worker.offer(session, THREAD, NOW)?;
        stale.scope.agreement[0] ^= 1;
        let request = [1; 16];
        assert!(queue
            .enqueue(session.home, request, &[stale], THREAD, NOW, NOW)?
            .is_none());
        let offers = [
            worker.offer(session, THREAD, NOW)?,
            worker.offer(session, THREAD, NOW)?,
        ];
        assert!(queue
            .enqueue(session.home, request, &offers, THREAD, NOW, NOW)?
            .is_none());
        let offers = &offers[..1];
        assert!(queue
            .enqueue(session.home, request, offers, THREAD, NOW - DAY, NOW)?
            .is_none());
        let ticket = queue
            .enqueue(session.home, request, offers, THREAD, NOW - DAY + 1, NOW)?
            .unwrap();
        assert!(queue.pending(session.home, NOW + 1)? == [ticket]);
        let queue = Home::open(keys.hub, session.home, keys.home, false)?;
        // Returning to an earlier clock must never release an expired job.
        assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
        assert!(queue.pending(session.home, NOW)? == [ticket]);
        let queue = Home::open(keys.hub, session.home, keys.home, false)?;
        assert_eq!(
            queue
                .advance(ticket, &mut worker, session, NOW)
                .unwrap_err(),
            "Ask again before starting this Alfred job"
        );
        assert!(queue.pending(session.home, NOW)?.is_empty());
        let row = &worker.target.book.rows[0];
        assert_eq!(row.phase, Phase::Finished(Outcome::Stopped));
        assert!(row.used.is_none() && row.acknowledged);
        Ok(())
    })
}

#[tokio::test]
async fn expiry_after_send_or_accept_still_requires_a_fresh_request() -> Result<(), String> {
    trial("home-sent-expiry", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let offer = worker.offer(session, THREAD, NOW)?;
        for n in 1..=2 {
            let ticket = queue
                .enqueue(
                    session.home,
                    [n; 16],
                    std::slice::from_ref(&offer),
                    THREAD,
                    NOW - DAY + 1,
                    NOW,
                )?
                .unwrap();
            if n == 1 {
                host.change_assistant(id, |a| {
                    a.modes.read = ActionMode::Ask;
                    Ok(())
                })?;
                assert!(queue.advance(ticket, &mut worker, session, NOW).is_err());
                host.change_assistant(id, |a| {
                    a.modes.read = ActionMode::Auto;
                    Ok(())
                })?;
            } else {
                assert_eq!(queue.advance(ticket, &mut worker, session, NOW)?, None);
            }
            assert_eq!(queue.advance(ticket, &mut worker, session, NOW + 1)?, None);
            let fresh = Home::open(keys.hub, session.home, keys.home, false)?;
            assert_eq!(
                fresh
                    .advance(ticket, &mut worker, session, NOW)
                    .unwrap_err(),
                "Ask again before starting this Alfred job"
            );
            assert!(worker
                .target
                .book
                .rows
                .iter()
                .all(|r| r.used.is_none() && r.acknowledged));
        }
        Ok(())
    })
}

#[tokio::test]
async fn repeated_enqueue_and_offline_stop_confirm_the_save_after_reopening() -> Result<(), String>
{
    trial("home-stop-sync", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let offer = worker.offer(session, THREAD, NOW)?;
        queue.fail_after_publish.set(true);
        assert!(queue
            .enqueue(session.home, [2; 16], &[offer], THREAD, NOW, NOW)
            .is_err());
        let queue = Home::open(keys.hub, session.home, keys.home, false)?;
        queue.fail_after_publish.set(true);
        assert!(queue
            .enqueue(session.home, [2; 16], &[], THREAD, NOW, NOW)
            .is_err());
        queue.fail_after_publish.set(false);
        let ticket = queue
            .enqueue(session.home, [2; 16], &[], THREAD, NOW, NOW)?
            .unwrap();
        queue.advance(ticket, &mut worker, session, NOW)?;
        queue.fail_after_publish.set(true);
        assert!(queue.cancel(ticket).is_err());
        let retry = Home::open(keys.hub, session.home, keys.home, false)?;
        retry.fail_after_publish.set(true);
        assert!(retry.cancel(ticket).is_err());
        retry.fail_after_publish.set(false);
        retry.cancel(ticket)?;
        let restored = Home::open(keys.hub, session.home, keys.home, false)?;
        assert_eq!(restored.advance(ticket, &mut worker, session, NOW)?, None);
        assert_eq!(
            restored.advance(ticket, &mut worker, session, NOW)?,
            Some(Outcome::Stopped)
        );
        assert!(worker.target.book.rows[0].used.is_none());
        Ok(())
    })
}

#[tokio::test]
async fn a_visible_result_needs_a_successful_save_before_acknowledgement() -> Result<(), String> {
    trial("home-result-sync", |host, id, session, keys, _, _| {
        let queue = Home::open(keys.hub, session.home, keys.home, true)?;
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let offer = worker.offer(session, THREAD, NOW)?;
        let ticket = queue
            .enqueue(session.home, [1; 16], &[offer], THREAD, NOW, NOW)?
            .unwrap();
        queue.advance(ticket, &mut worker, session, NOW)?;
        queue.fail_after_publish.set(true);
        assert!(queue.advance(ticket, &mut worker, session, NOW).is_err());
        let file = keys.hub.store().root().join(QUEUE);
        let data: Value = serde_json::from_slice(&authority_file::read(&file).unwrap()).unwrap();
        assert!(data["entries"][0]["state"]["Finished"].is_object());
        let reopened = Home::open(keys.hub, session.home, keys.home, false)?;
        reopened.fail_after_publish.set(true);
        assert!(reopened.advance(ticket, &mut worker, session, NOW).is_err());
        assert!(!worker.target.book.rows[0].acknowledged);
        reopened.fail_after_publish.set(false);
        assert_eq!(
            reopened.advance(ticket, &mut worker, session, NOW)?,
            Some(Outcome::Done("idle".into()))
        );
        assert!(worker.target.book.rows[0].acknowledged);
        Ok(())
    })
}

#[tokio::test]
async fn only_a_clean_off_ledger_can_rotate_and_retired_agreements_stay_retired(
) -> Result<(), String> {
    trial("job-rotation", |host, id, session, keys, _, _| {
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let request = request(&mut worker, session)?;
        worker.status(session, &request, Step::Stop, NOW)?;
        let old = request.job.scope;
        let next = Scope {
            agreement: random_id()?,
            ..old
        };
        let path = host.store().root().join(RECEIPTS);
        let before = authority_file::read(&path).unwrap();
        assert!(Target::load(next, Some(&before), |_| Ok(()), true).is_err());
        session.computer.off()?;
        Worker::retire(host, session.computer)?;
        let retired = authority_file::read(&path).unwrap();
        assert!(Target::open(next, Some(&retired), |_| Ok(())).is_err());
        let other_service = Scope {
            machine: [4; 32],
            ..next
        };
        assert!(Target::load(other_service, Some(&retired), |_| Ok(()), true).is_err());

        // Test only ledger rotation. A live Worker additionally requires
        // a fresh enrollment, both authenticated links and a joined handoff.
        let mut updated = vec![];
        let mut target = Target::load(
            next,
            Some(&retired),
            |saved| {
                updated = saved.to_vec();
                Ok(())
            },
            true,
        )?;
        let ticket = request.job.ticket()?;
        assert!(target.stop(ticket).is_err());
        let new_job = Job::new(next, NOW, [2; 32], [3; 16])?;
        target.stop(new_job.ticket()?)?;
        assert!(target.book.retired.contains(&old.agreement));
        target.off()?;
        drop(target);
        assert!(Target::load(old, Some(&updated), |_| Ok(()), true).is_err());
        assert!(Worker::open(host, id, keys.service, session, true, NOW).is_err());
        Ok(())
    })
}
