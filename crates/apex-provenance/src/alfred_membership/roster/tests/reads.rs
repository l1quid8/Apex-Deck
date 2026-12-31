use super::*;
use access::{Connection, PendingRead, Read, ReadResponse, ReadSession};

fn channel(peer: Key) -> Connection {
    Connection::from_transport(Some(peer), BINDING).unwrap()
}

fn answer(
    reader: &mut Node,
    machine: Connection,
    pending: &PendingRead,
) -> Result<ReadResponse, String> {
    reader
        .journal
        .alfred_replica(501, FOLDER, reader.roots, reader.site)?
        .answer_read(machine, &wire(pending.challenge()), &reader.key, NOW)
}

fn session(machine: &mut Node, reader: &mut Node) -> (Connection, ReadSession) {
    let inbound = channel(match reader.site {
        Site::Phone => reader.roots.phone_endpoint,
        Site::Computer(d) => d.endpoint,
        Site::Home => panic!(),
    });
    let outbound = channel(match machine.site {
        Site::Home => machine.roots.home,
        Site::Computer(d) => d.endpoint,
        Site::Phone => panic!(),
    });
    let pending = machine.open().start_read(inbound, NOW).unwrap();
    let proof = answer(reader, outbound, &pending).unwrap();
    let session = machine
        .open()
        .finish_read(pending, inbound, wire(&proof), NOW)
        .unwrap();
    (inbound, session)
}

#[test]
fn only_an_independent_listed_signer_can_answer_on_the_original_channel() {
    let (mut phone, mut home, mut mac, pc) = setup();
    mac.enroll(&mut phone);
    let roots = home.roots;
    let d = mac.device();
    let inbound = channel(d.endpoint);
    let outbound = channel(roots.home);
    assert!(home.open().start_read(inbound, NOW).is_err());
    renew(&mut phone, &mut home, &mut [&mut mac]);
    assert!(Connection::from_transport(None, BINDING).is_err());
    assert!(Connection::from_transport(Some(d.endpoint), [0; 32]).is_err());
    for peer in [
        pc.device().endpoint,
        d.service,
        d.link,
        roots.phone,
        roots.home,
    ] {
        assert!(home.open().start_read(channel(peer), NOW).is_err());
    }
    let pending = home.open().start_read(inbound, NOW).unwrap();
    assert!(answer(&mut phone, outbound, &pending).is_err());
    assert!(answer(&mut mac, channel(pc.device().endpoint), &pending).is_err());
    let mut local = mac
        .journal
        .alfred_replica(501, FOLDER, roots, mac.site)
        .unwrap();
    assert!(local
        .answer_read(outbound, pending.challenge(), &mac.link, NOW)
        .is_err());
    let other = Connection::from_transport(Some(roots.home), [7; 32]).unwrap();
    let wrong = answer(&mut mac, other, &pending).unwrap();
    assert!(home
        .open()
        .finish_read(pending, inbound, wrong, NOW)
        .is_err());

    let first = home.open().start_read(inbound, NOW).unwrap();
    let second = home.open().start_read(inbound, NOW).unwrap();
    let proof = answer(&mut mac, outbound, &first).unwrap();
    assert!(home
        .open()
        .finish_read(second, inbound, wire(&proof), NOW)
        .is_err());
    assert!(home
        .open()
        .finish_read(first, inbound, proof, NOW + 30_000)
        .is_err());
}

#[test]
fn a_phone_removal_stops_live_text_and_an_unfinished_handshake() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let (inbound, mut live) = session(&mut mac, &mut phone);
    let (other, mut chat) = session(&mut home, &mut phone);
    mac.open()
        .check_read(&mut live, inbound, Read::LiveText, NOW)
        .unwrap();
    home.open()
        .check_read(&mut chat, other, Read::Chat, NOW)
        .unwrap();
    let pending = mac.open().start_read(inbound, NOW).unwrap();
    let proof = answer(&mut phone, channel(mac.device().endpoint), &pending).unwrap();
    let notice = mac.remove(Target::Phone).unwrap();
    mac.open().observe(wire(&notice)).unwrap();
    assert!(mac
        .open()
        .check_read(&mut live, inbound, Read::LiveText, NOW)
        .is_err());
    assert!(mac
        .open()
        .finish_read(pending, inbound, proof, NOW)
        .is_err());
    phone.leave(notice);
    home.catch_up(&mut phone);
    assert!(home
        .open()
        .check_read(&mut chat, other, Read::Memory, NOW)
        .is_err());
    home.restart();
    assert!(home.open().start_read(other, NOW).is_err());
}

#[test]
fn local_off_closes_the_computers_own_window_before_sync() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let local = channel(mac.device().endpoint);
    let pending = mac.open().start_read(local, NOW).unwrap();
    let proof = answer(&mut mac, local, &pending).unwrap();
    let mut window = mac.open().finish_read(pending, local, proof, NOW).unwrap();
    mac.open()
        .check_read(&mut window, local, Read::Brief, NOW)
        .unwrap();
    let (peer, mut live) = session(&mut mac, &mut phone);
    mac.open().off().unwrap();
    assert!(mac
        .open()
        .check_read(&mut window, local, Read::Brief, NOW)
        .is_err());
    assert!(mac
        .open()
        .check_read(&mut live, peer, Read::Chat, NOW)
        .is_err());
    mac.restart();
    assert!(mac.open().start_read(local, NOW).is_err());
}

#[test]
fn a_new_agreement_for_the_same_computer_cannot_revive_a_read() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let (inbound, mut live) = session(&mut home, &mut mac);
    home.open()
        .check_read(&mut live, inbound, Read::File, NOW)
        .unwrap();
    let target = phone.open().target(mac.device().service).unwrap();
    let removal = phone.remove(target).unwrap();
    phone.leave(removal);
    mac.catch_up(&mut phone);
    mac.rotate_link();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    assert!(home
        .open()
        .check_read(&mut live, inbound, Read::File, NOW)
        .is_err());
    let (_, mut fresh) = session(&mut home, &mut mac);
    home.open()
        .check_read(&mut fresh, inbound, Read::File, NOW)
        .unwrap();
}

#[test]
fn a_reader_cannot_move_between_connections_or_replicas_or_outlive_freshness() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let (peer, mut live) = session(&mut home, &mut phone);
    let switched = Connection::from_transport(Some(phone.roots.phone_endpoint), [9; 32]).unwrap();
    assert!(home
        .open()
        .check_read(&mut live, switched, Read::Step, NOW)
        .is_err());
    assert!(home
        .open()
        .check_read(&mut live, peer, Read::Step, NOW)
        .is_err());
    let (_, mut live) = session(&mut home, &mut phone);
    assert!(mac
        .open()
        .check_read(&mut live, peer, Read::Step, NOW)
        .is_err());
    let (_, mut live) = session(&mut home, &mut phone);
    assert!(home
        .open()
        .check_read(&mut live, channel(mac.device().endpoint), Read::Step, NOW)
        .is_err());
    let (_, mut live) = session(&mut home, &mut phone);
    let until = NOW + FRESH_MS;
    home.open()
        .check_read(&mut live, peer, Read::SearchHit, until - 1)
        .unwrap();
    assert!(home
        .open()
        .check_read(&mut live, peer, Read::SearchHit, until)
        .is_err());
    home.restart();
    assert!(home.open().start_read(peer, NOW).is_err());
}

fn mark(node: &mut Node, assistant: Key, id: &str) {
    let mut r = node.open();
    r.checkpoint(assistant, NOW)
        .unwrap()
        .present(
            &mut r,
            BTreeSet::from([id.to_owned()]),
            |_| Ok(NOW),
            || Ok(()),
        )
        .unwrap();
}

fn erased(node: &Node) -> bool {
    let key = document_key(501, FOLDER, CHECKPOINTS).unwrap();
    node.journal.documents[&key].value == json!({"owner":null, "entries":{}})
}

#[test]
fn protected_reader_progress_survives_restart_and_rejects_a_stale_display() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let key = [2; 32];
    let id = "a".repeat(64);
    let other = "b".repeat(64);
    assert!(home.open().checkpoint(key, NOW).is_err());
    let stale = mac.open().checkpoint(key, NOW).unwrap();
    mark(&mut mac, key, &id);
    assert!(stale
        .present(
            &mut mac.open(),
            BTreeSet::new(),
            |_| Ok(NOW),
            || panic!("Concurrent read displayed a stale snapshot")
        )
        .is_err());
    mark(&mut mac, [3; 32], &other);
    mac.restart();
    pc.catch_up(&mut phone);
    pc.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    assert!(mac.open().checkpoint(key, NOW).unwrap().contains(&id));
    assert!(!mac.open().checkpoint(key, NOW).unwrap().contains(&other));
    assert!(mac
        .open()
        .checkpoint([3; 32], NOW)
        .unwrap()
        .contains(&other));
    assert!(!phone.open().checkpoint(key, NOW).unwrap().contains(&id));
    for trusted in [true, false] {
        assert!(mac
            .journal
            .read_document(501, FOLDER, CHECKPOINTS, trusted)
            .is_err());
        assert!(mac
            .journal
            .write_document(501, FOLDER, CHECKPOINTS, 2, json!({}), trusted)
            .is_err());
    }
    let saved = document_key(501, FOLDER, CHECKPOINTS).unwrap();
    mac.journal.documents.get_mut(&saved).unwrap().value = json!({"invalid":true});
    assert!(mac.open().checkpoint(key, NOW).is_err());
    // Installed and enrollment Off enter through Membership without pins.
    mac.journal
        .alfred_membership(501, FOLDER)
        .unwrap()
        .off()
        .unwrap();
    mac.restart();
    assert!(erased(&mac));
    assert!(mac.open().checkpoint(key, NOW).is_err());
}

#[test]
fn reader_progress_does_not_advance_after_display_failure_expiry_or_invalid_ids() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let key = [7; 32];
    let id = "c".repeat(64);
    let mut r = mac.open();
    let ids = BTreeSet::from([id.clone()]);
    assert!(r
        .checkpoint(key, NOW)
        .unwrap()
        .present(
            &mut r,
            BTreeSet::from(["words".into()]),
            |_| Ok(NOW),
            || panic!("Invalid ids reached display")
        )
        .is_err());
    let mut calls = 0;
    assert!(r
        .checkpoint(key, NOW)
        .unwrap()
        .present(
            &mut r,
            ids.clone(),
            |_| {
                calls += 1;
                if calls == 1 {
                    Ok(NOW)
                } else {
                    Err("Expired reader".into())
                }
            },
            || Ok(())
        )
        .is_err());
    assert_eq!(calls, 2);
    assert!(r
        .checkpoint(key, NOW)
        .unwrap()
        .present(&mut r, ids, |_| Ok(NOW), || Err("Display closed".into()))
        .is_err());
    assert!(!r.checkpoint(key, NOW).unwrap().contains(&id));
}

#[test]
fn interrupted_reader_save_requires_reopen_and_obeys_the_durable_outcome() {
    use enrollment::Store;
    for landed in [false, true] {
        let (mut phone, mut home, mut mac, _) = setup();
        mac.enroll(&mut phone);
        renew(&mut phone, &mut home, &mut [&mut mac]);
        let mut disk = serde_json::to_vec(&mac.journal).unwrap();
        let key = [2; 32];
        let id = "a".repeat(64);
        let owner = public(&mac.key);
        let mut store = Store::new(Journal::open(&disk, &owner).unwrap(), |j| {
            if landed {
                disk = serde_json::to_vec(j).unwrap();
            }
            Err("Lost save acknowledgement".into())
        })
        .unwrap();
        let mut displayed = false;
        let result = store.with_replica(501, FOLDER, mac.roots, mac.site, |r| {
            r.checkpoint(key, NOW)?.present(
                r,
                BTreeSet::from([id.clone()]),
                |_| Ok(NOW),
                || {
                    displayed = true;
                    Ok(())
                },
            )
        });
        assert!(displayed && result.is_err());
        assert!(store
            .with_replica(501, FOLDER, mac.roots, mac.site, |_| Ok(()))
            .is_err());
        drop(store);
        mac.journal = Journal::open(&disk, &owner).unwrap();
        assert_eq!(
            mac.open().checkpoint(key, NOW).unwrap().contains(&id),
            landed
        );
    }
}

#[test]
fn removal_discards_the_local_reader_record_and_stopping_retires_the_phone() {
    let (mut phone, mut home, mut mac, _) = setup();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac]);
    let id = "d".repeat(64);
    mark(&mut phone, [3; 32], &id);
    mark(&mut mac, [3; 32], &id);
    let target = phone.open().target(mac.device().service).unwrap();
    let notice = phone.remove(target).unwrap();
    let leave = phone.leave(notice);
    mac.open().apply(leave, NOW).unwrap();
    mac.restart();
    assert!(erased(&mac));
    assert!(!erased(&phone));
    let notice = phone.remove(Target::Home).unwrap();
    assert!(erased(&phone));
    phone.leave(notice);
    phone.restart();
    assert!(erased(&phone));
}
