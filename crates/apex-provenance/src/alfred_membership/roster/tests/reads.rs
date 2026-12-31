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
