use super::*;
use crate::{
    one_alfred::handoff::{Channel, Handoff},
    personal::tests::delivery_machine,
    personal_workspace::{AssistantProjectBinding, ProjectRef, ProjectTools},
    storage::SavedRoom,
};
use apex_provenance::{
    alfred_membership::{
        challenge::{PendingMatch, Side},
        roster::{Computer, Renewal, Roots, Site},
    },
    new_key, Journal,
};

const NOW: u64 = 1_800_000_000_000;
const THREAD: &str = "status-trial";

struct Trial<'a> {
    hub: &'a Host,
    assistant: &'a str,
    home: &'a Ed25519KeyPair,
    service: &'a Ed25519KeyPair,
    link: &'a Ed25519KeyPair,
}

fn trial(
    label: &str,
    test: impl FnOnce(
        &Host,
        &str,
        &mut Session<'_, '_>,
        Trial<'_>,
        &mut Replica<'_>,
        &Ed25519KeyPair,
    ) -> Result<(), String>,
) -> Result<(), String> {
    let (host, root, id) = delivery_machine(label);
    let (hub, other, hid) = delivery_machine(&format!("{label}-hub"));
    let cwd = host.personal_get(&id)?.allowed_folders[0].clone();
    host.store()
        .save_session(&json!({"workspaces":[{"id":"w", "path":cwd}]}))?;
    host.store().save_room(
        THREAD,
        &SavedRoom {
            cwd: Some(cwd.clone()),
            mounts: vec![],
            snapshot: apex_core::Room::new(vec![], Default::default()).snapshot(),
        },
    )?;
    host.change_assistant(&id, |a| {
        a.projects.push(AssistantProjectBinding {
            project: ProjectRef {
                host_id: a.host_id.clone(),
                workspace_id: "w".into(),
                cwd,
            },
            tools: ProjectTools::Full,
        });
        Ok(())
    })?;

    let (phone_key, home_key, service, link) = (new_key()?, new_key()?, new_key()?, new_key()?);
    let roots = Roots {
        alfred: [3; 16],
        phone: signing_identity(&phone_key),
        home: signing_identity(&home_key),
        phone_endpoint: signing_identity(&new_key()?),
    };
    let device = Computer {
        service: signing_identity(&service),
        link: signing_identity(&link),
        endpoint: signing_identity(&new_key()?),
    };
    let (mut pj, mut hj, mut cj) = (Journal::new(), Journal::new(), Journal::new());
    let mut phone = pj.alfred_replica(501, "/phone", roots, Site::Phone)?;
    let mut home = hj.alfred_replica(501, "/hub", roots, Site::Home)?;
    let mut computer = cj.alfred_replica(501, "/target", roots, Site::Computer(device))?;
    let (attempt, pins) = computer.begin(NOW)?;
    let expected = phone.pins_for(device)?;
    let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins)?)?;
    let right = PendingMatch::begin(Side::Phone, attempt.binding(&expected)?)?;
    let commit = left.commitment();
    let left = left.lock(right.commitment())?;
    let right = right.lock(commit)?;
    let reveal = left.reveal();
    let code = left.finish(right.reveal())?;
    let choice = sign(
        &phone_key,
        &attempt.selection(&expected, right.finish(reveal)?, &code.digits())?,
    )?;
    let pressed = sign(&service, &attempt.confirmation(&pins, &code, &choice, NOW)?)?;
    let join = computer.confirm(&code, &choice, &pressed, NOW)?;
    let entry = phone.accept_join(join, &phone_key, NOW)?;
    computer.apply(entry.clone(), NOW)?;
    home.apply(entry, NOW)?;
    let word = Renewal {
        issued: NOW,
        signatures: vec![
            phone.attest(NOW, &phone_key, NOW)?,
            computer.attest(NOW, &service, NOW)?,
        ],
    };
    computer.renew(word.clone(), NOW)?;
    home.renew(word, NOW)?;
    let binding = [9; 32];
    let pending = home.start_link(device.endpoint, binding, NOW)?;
    let (answer, computer_link) = computer.answer_link(
        roots.home,
        binding,
        pending.challenge(),
        &service,
        &link,
        NOW,
    )?;
    let home_link = home.finish_link(pending, answer, NOW)?;
    let mut session = Session {
        home: &mut home,
        computer: &mut computer,
        home_link: &home_link,
        computer_link: &computer_link,
        home_peer: device.endpoint,
        computer_peer: roots.home,
        binding,
    };

    assert!(Worker::open(&host, &id, &service, &mut session, true, NOW).is_err());
    let handoff = Handoff::new(
        roots.alfred,
        attempt.id,
        device.service,
        roots.home,
        id.clone(),
        hid.clone(),
        "api.openai.com".into(),
    )?;
    {
        let mut source = Channel::linked_at(
            session.computer,
            session.computer_link,
            session.computer_peer,
            binding,
            || NOW,
        );
        let mut destination = Channel::linked_at(
            session.home,
            session.home_link,
            session.home_peer,
            binding,
            || NOW,
        );
        let turn = handoff.begin(&host, &mut source)?;
        let frame = handoff
            .send(&host, turn, false, &mut source, |doc| sign(&service, doc))?
            .unwrap();
        let receipt =
            handoff.receive(&hub, &frame, &mut destination, |doc| sign(&home_key, doc))?;
        handoff.confirm(&host, &receipt, &mut source)?;
    }
    let fixtures = Trial {
        hub: &hub,
        assistant: &hid,
        home: &home_key,
        service: &service,
        link: &link,
    };
    let result = test(&host, &id, &mut session, fixtures, &mut phone, &phone_key);
    drop((host, hub));
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(other).unwrap();
    result
}

fn request(worker: &mut Worker<'_>, session: &mut Session<'_, '_>) -> Result<Status, String> {
    let mut offer = worker.offer(session, THREAD, NOW)?;
    let key = offer.machine.id;
    offer.machine.awake = false;
    assert!(
        matches!(plan(session.home, std::slice::from_ref(&offer), THREAD, NOW, NOW)?, Plan::Wait(saved) if saved.job.scope.machine == key)
    );
    offer.machine.awake = true;
    let Plan::Send(request) = plan(session.home, &[offer], THREAD, NOW, NOW)? else {
        return Err("Expected automatic thread routing".into());
    };
    assert_eq!(request.job.scope.machine, key);
    Ok(request)
}

#[tokio::test]
async fn start_requires_local_project_authority_and_an_unambiguous_worker() -> Result<(), String> {
    trial("jobs-start-grants", |host, id, _, _, _, _| {
        let mut session = host.store().session()?.unwrap();
        let profile = json!({
            "id":"coder", "display_name":"Coder", "persona":"", "access":"read",
            "backend":{"kind":"scripted","lines":["Done"]}
        });
        session["profiles"] = json!([profile]);
        session = host.store().save_session_snapshot(&session)?;
        let select = || launch::ThreadTarget::local(host, id, "w", vec!["coder".into()]);
        assert!(select().is_err());
        host.change_assistant(id, |a| {
            a.workspace_config_version = Some(4);
            a.profile.as_mut().unwrap().access = apex_core::Access::Full;
            a.policy = Some(Default::default());
            Ok(())
        })?;
        select()?;
        session["profiles"] = json!([profile, profile]);
        session = host.store().save_session_snapshot(&session)?;
        assert_eq!(session["profiles"].as_array().unwrap().len(), 2);
        assert!(select().is_err());
        session["profiles"] = json!([profile]);
        host.store().save_session(&session)?;
        select()?;
        host.change_assistant(id, |a| {
            a.budget.daily_limit_micros = Some(1_000_000);
            Ok(())
        })?;
        assert!(select().is_err());
        host.change_assistant(id, |a| {
            a.budget.daily_limit_micros = None;
            a.allowed_folders.clear();
            Ok(())
        })?;
        assert!(select().is_err());
        Ok(())
    })
}

#[tokio::test]
async fn actual_thread_status_rechecks_policy_replays_results_and_retires_on_off(
) -> Result<(), String> {
    trial("jobs-effects", |host, id, session, keys, _, _| {
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let mut stale = worker.offer(session, THREAD, NOW)?;
        stale.scope.agreement[0] ^= 1;
        assert!(matches!(
            plan(session.home, &[stale], THREAD, NOW, NOW)?,
            Plan::Ask
        ));
        let req = request(&mut worker, session)?;
        for _ in 0..5 {
            worker.status(session, &req, Step::Accept, NOW)?;
        }
        let folders = host.change_assistant(id, |a| Ok(std::mem::take(&mut a.allowed_folders)))?;
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        host.change_assistant(id, |a| {
            a.allowed_folders = folders;
            a.budget.daily_limit_micros = Some(0);
            Ok(())
        })?;
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        host.change_assistant(id, |a| {
            a.budget.daily_limit_micros = None;
            a.modes.read = ActionMode::Ask;
            Ok(())
        })?;
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        host.change_assistant(id, |a| {
            a.modes.read = ActionMode::Auto;
            Ok(())
        })?;
        session.binding[0] ^= 1;
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        session.binding[0] ^= 1;
        worker.status(session, &req, Step::Dispatch, NOW)?;
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        let mut reboot = Worker::open(host, id, keys.service, session, false, NOW)?;
        assert!(worker.status(session, &req, Step::Poll, NOW).is_err());
        let result = Outcome::Done("idle".into());
        for _ in 0..2 {
            assert!(
                matches!(reboot.status(session,&req,Step::Poll,NOW)?, Reply::Pending(Some(saved)) if saved.result == result)
            );
        }
        let ack = sign(keys.home, &receipt_document(req.job.ticket()?, &result))?;
        reboot.status(session, &req, Step::Acknowledge(&ack), NOW)?;
        assert!(matches!(
            reboot.status(session, &req, Step::Poll, NOW)?,
            Reply::Pending(None)
        ));

        let last = request(&mut reboot, session)?;
        reboot.status(session, &last, Step::Accept, NOW)?;
        reboot.status(session, &last, Step::Dispatch, NOW)?;
        session.computer.off()?;
        assert!(reboot.status(session, &last, Step::Poll, NOW).is_err());
        Worker::retire(host, session.computer, false)?;
        Worker::retire(host, session.computer, false)?;
        assert!(Worker::open(host, id, keys.service, session, false, NOW).is_err());
        let bytes = authority_file::read(&host.store().root().join(RECEIPTS)).unwrap();
        let saved: Book = serde_json::from_slice(&bytes).unwrap();
        assert!(saved.off && saved.rows.is_empty());
        Ok(())
    })
}

#[tokio::test]
async fn durable_stop_fresh_resume_interrupted_dispatch_and_pending_removal() -> Result<(), String>
{
    trial(
        "jobs-recovery",
        |host, id, session, keys, phone, phone_key| {
            let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
            let stopped = request(&mut worker, session)?;
            worker.status(session, &stopped, Step::Stop, NOW)?;
            let req = request(&mut worker, session)?;
            worker.status(session, &req, Step::Accept, NOW)?;
            let mut reboot = Worker::open(host, id, keys.service, session, false, NOW)?;
            reboot.status(session, &stopped, Step::Accept, NOW)?;
            assert!(reboot
                .status(session, &stopped, Step::Dispatch, NOW)
                .is_err());
            assert!(matches!(
                reboot.status(session, &stopped, Step::Poll, NOW)?,
                Reply::Pending(Some(Report {
                    result: Outcome::Stopped,
                    ..
                }))
            ));
            let Reply::Held(boot) = reboot.status(session, &req, Step::Accept, NOW)? else {
                panic!()
            };
            assert!(reboot.status(session, &req, Step::Dispatch, NOW).is_err());
            let proof = sign(keys.home, &sync_document(req.job.ticket()?, boot))?;
            reboot.status(session, &req, Step::Resume(&proof), NOW)?;
            assert!(reboot
                .status(session, &req, Step::Resume(&proof), NOW)
                .is_err());
            // Simulate process loss after the durable attempt and before the effect.
            reboot.locked(session, THREAD, NOW, |target, local, _| {
                target.start(&req.job, local, NOW)
            })?;
            let mut next = Worker::open(host, id, keys.service, session, false, NOW)?;
            assert!(matches!(
                next.status(session, &req, Step::Poll, NOW)?,
                Reply::Pending(Some(Report {
                    result: Outcome::Unknown,
                    ..
                }))
            ));
            assert!(next.status(session, &req, Step::Dispatch, NOW).is_err());
            let final_job = request(&mut next, session)?;
            next.status(session, &final_job, Step::Accept, NOW)?;
            let target = phone.target(req.job.scope.machine).unwrap();
            session
                .home
                .observe(phone.removal_request(target, phone_key)?)?;
            assert!(next
                .status(session, &final_job, Step::Dispatch, NOW)
                .is_err());
            assert!(next.status(session, &req, Step::Poll, NOW).is_err());
            assert!(session.home.work_routes(NOW).is_err());
            Ok(())
        },
    )
}

#[tokio::test]
async fn expiration_retires_the_renewal_and_does_not_revive_on_clock_rollback() -> Result<(), String>
{
    trial("jobs-expiry", |host, id, session, keys, _, _| {
        let mut worker = Worker::open(host, id, keys.service, session, true, NOW)?;
        let req = request(&mut worker, session)?;
        worker.status(session, &req, Step::Accept, NOW)?;
        assert!(worker
            .status(session, &req, Step::Dispatch, NOW + DAY)
            .is_err());
        assert!(worker.status(session, &req, Step::Dispatch, NOW).is_err());
        Ok(())
    })
}

mod home;
