use super::*;
use crate::{new_key, sign, Change};
use challenge::PendingMatch;
use ring::signature::{Ed25519KeyPair, KeyPair};

const NOW: u64 = 1_800_000_000_000;

fn public(key: &Ed25519KeyPair) -> Key {
    key.public_key().as_ref().try_into().unwrap()
}

struct Devices {
    phone: Ed25519KeyPair,
    computer: Ed25519KeyPair,
    peers: [Ed25519KeyPair; 2],
    pins: Pins,
}

impl Devices {
    fn new() -> Self {
        let phone = new_key().unwrap();
        let computer = new_key().unwrap();
        let peers = [new_key().unwrap(), new_key().unwrap()];
        let pins = Pins {
            alfred: [1; 16],
            home: [2; 32],
            phone: public(&phone),
            phone_endpoint: [3; 32],
            computer_endpoint: [4; 32],
            service: public(&computer),
            link: [5; 32],
            computers: [public(&computer), public(&peers[0]), public(&peers[1])].into(),
            list_revision: 10,
            list_digest: [6; 32],
        };
        Self {
            phone,
            computer,
            peers,
            pins,
        }
    }

    fn match_codes(&self, attempt: &Attempt) -> (MatchedCode, MatchedCode) {
        let binding = attempt.binding(&self.pins).unwrap();
        let phone = PendingMatch::begin(Side::Phone, binding).unwrap();
        let computer = PendingMatch::begin(Side::Computer, binding).unwrap();
        let pc_commit = computer.commitment();
        let computer = computer.lock(phone.commitment()).unwrap();
        let phone = phone.lock(pc_commit).unwrap();
        let pc_reveal = computer.reveal();
        let computer = computer.finish(phone.reveal()).unwrap();
        let phone = phone.finish(pc_reveal).unwrap();
        (phone, computer)
    }

    fn compare(&self, attempt: &Attempt) -> (MatchedCode, Signed, Signed) {
        let (phone, computer) = self.match_codes(attempt);
        let code = computer.digits();
        assert!(phone.choices().unwrap().contains(&code));
        let selected = sign(
            &self.phone,
            &attempt.selection(&self.pins, phone, &code).unwrap(),
        )
        .unwrap();
        let confirmed = attempt
            .confirmation(&self.pins, &computer, &selected, attempt.started_ms)
            .unwrap();
        (
            computer,
            selected,
            sign(&self.computer, &confirmed).unwrap(),
        )
    }

    fn match_computer(&self, membership: &mut Membership<'_>) -> Attempt {
        let attempt = membership.begin(&self.pins, NOW).unwrap();
        let (local, phone, pc) = self.compare(&attempt);
        membership
            .confirm(&self.pins, &local, &phone, &pc, NOW + 1)
            .unwrap();
        assert_eq!(membership.status(&self.pins, NOW + 1), Status::NeedsRefresh);
        attempt
    }

    fn word(&self, attempt: &Attempt, at: u64) -> (Signed, Vec<(Key, Signed)>) {
        let payload = attempt.freshness(at);
        let peers = self
            .peers
            .iter()
            .map(|key| (public(key), sign(key, &payload).unwrap()))
            .collect();
        (sign(&self.phone, &payload).unwrap(), peers)
    }
}

fn local(journal: &mut Journal) -> Membership<'_> {
    journal.alfred_membership(501, "/data").unwrap()
}

#[test]
fn legacy_device_registry_and_generic_broker_cannot_enroll() {
    let mut journal = Journal::new();
    let d = Devices::new();
    journal
        .write_document(
            501,
            "/data",
            "devices.json",
            0,
            json!({"version":1, "devices":[{"endpointId":"legacy"}],"revoked":[]}),
            true,
        )
        .unwrap();
    for trusted in [true, false] {
        assert!(journal
            .read_document(501, "/data", LEDGER, trusted)
            .is_err());
        assert!(journal
            .write_document(501, "/data", LEDGER, 0, json!({"state":"matched"}), trusted)
            .is_err());
    }
    assert!(journal.alfred_membership(501, "relative").is_err());
    assert_eq!(local(&mut journal).status(&d.pins, NOW), Status::Off);
    d.match_computer(&mut local(&mut journal));
    for (user, folder) in [(502, "/data"), (501, "/other")] {
        assert_eq!(
            journal
                .alfred_membership(user, folder)
                .unwrap()
                .status(&d.pins, NOW + 1),
            Status::Off
        );
    }
    journal
        .documents
        .get_mut(&document_key(501, "/data", LEDGER).unwrap())
        .unwrap()
        .value = json!({"state":"unknown"});
    assert!(journal.alfred_membership(501, "/data").is_err());
}

#[test]
fn requires_two_distinct_current_pins_and_the_exact_attempt() {
    let mut journal = Journal::new();
    let mut m = local(&mut journal);
    let d = Devices::new();
    let mut changed = d.pins.clone();
    changed.phone = changed.service;
    assert!(m.begin(&changed, NOW).is_err());
    let a = m.begin(&d.pins, NOW).unwrap();
    assert!(m.begin(&d.pins, NOW).is_err());
    let (wrong_phone, computer) = d.match_codes(&a);
    let choices = wrong_phone.choices().unwrap();
    let wrong = choices.iter().find(|n| **n != computer.digits()).unwrap();
    assert!(a.selection(&d.pins, wrong_phone, wrong).is_err());
    let (local, phone, pc) = d.compare(&a);
    assert!(a.confirmation(&d.pins, &computer, &phone, NOW).is_err());
    for wrong in [
        Pins {
            home: [7; 32],
            ..d.pins.clone()
        },
        Pins {
            list_revision: 11,
            ..d.pins.clone()
        },
        Pins {
            phone_endpoint: [8; 32],
            ..d.pins.clone()
        },
        Pins {
            link: [9; 32],
            ..d.pins.clone()
        },
        Pins {
            list_digest: [10; 32],
            ..d.pins.clone()
        },
    ] {
        assert!(m.confirm(&wrong, &local, &phone, &pc, NOW).is_err());
    }
    let impostor = sign(&new_key().unwrap(), &verify(&d.pins.service, &pc).unwrap()).unwrap();
    assert!(m.confirm(&d.pins, &local, &phone, &impostor, NOW).is_err());
    assert!(m.confirm(&d.pins, &local, &phone, &phone, NOW).is_err());
    let wrong_button = sign(&d.computer, &verify(&d.pins.phone, &phone).unwrap()).unwrap();
    assert!(m
        .confirm(&d.pins, &local, &phone, &wrong_button, NOW)
        .is_err());
    assert!(m.confirm(&d.pins, &local, &phone, &pc, NOW - 1).is_err());
    assert!(m
        .confirm(&d.pins, &local, &phone, &pc, NOW + CHECK_MS)
        .is_err());
    assert_eq!(m.status(&d.pins, NOW + CHECK_MS), Status::Off);
    m.cancel(a.id).unwrap();
    let b = m.begin(&d.pins, NOW + 1).unwrap();
    assert_ne!(a.id, b.id);
    assert!(m.cancel(a.id).is_err());
    assert!(m.confirm(&d.pins, &local, &phone, &pc, NOW + 1).is_err());
    let (local, phone, pc) = d.compare(&b);
    m.confirm(&d.pins, &local, &phone, &pc, NOW + 2).unwrap();
    assert!(m.confirm(&d.pins, &local, &phone, &pc, NOW + 2).is_err());
}

#[test]
fn renewal_requires_every_removing_peer_and_expires_from_issue_not_arrival() {
    let d = Devices::new();
    let mut journal = Journal::new();
    let mut m = local(&mut journal);
    let a = d.match_computer(&mut m);
    let at = NOW + 5;
    let (phone, peers) = d.word(&a, at);
    assert!(m.refresh(&d.pins, at, &phone, &peers[..1], at).is_err());
    assert!(m
        .refresh(
            &d.pins,
            at,
            &phone,
            &[peers[0].clone(), peers[0].clone()],
            at
        )
        .is_err());
    assert!(m.refresh(&d.pins, at, &peers[0].1, &peers, at).is_err());
    assert!(m.refresh(&d.pins, at, &phone, &peers, at - 1).is_err());
    assert!(m
        .refresh(&d.pins, at, &phone, &peers, at + FRESH_MS)
        .is_err());
    m.refresh(&d.pins, at, &phone, &peers, at + FRESH_MS - 1)
        .unwrap();
    assert_eq!(m.status(&d.pins, at + FRESH_MS - 1), Status::Current);
    assert_eq!(m.status(&d.pins, at + FRESH_MS), Status::NeedsRefresh);
    let another = Pins {
        list_revision: 11,
        ..d.pins.clone()
    };
    assert_eq!(m.status(&another, at + FRESH_MS - 1), Status::Off);
    let (new_phone, _) = d.word(&a, at + FRESH_MS);
    assert!(m
        .refresh(&d.pins, at + FRESH_MS, &new_phone, &peers, at + FRESH_MS)
        .is_err());
    assert!(m
        .refresh(&d.pins, at, &phone, &peers, at + FRESH_MS)
        .is_err());
}

#[test]
fn offline_removal_survives_log_replay_and_old_agreements_cannot_rejoin() {
    let mut d = Devices::new();
    let mut journal = Journal::new();
    let a = d.match_computer(&mut local(&mut journal));
    let (phone, peers) = d.word(&a, NOW + 2);
    local(&mut journal)
        .refresh(&d.pins, NOW + 2, &phone, &peers, NOW + 2)
        .unwrap();
    journal.committed();
    let snapshot = serde_json::to_vec(&journal).unwrap();
    let mut restarted = Journal::open(&snapshot, &d.pins.service).unwrap();
    assert_eq!(
        local(&mut restarted).status(&d.pins, NOW + 3),
        Status::Current
    );
    local(&mut restarted).off().unwrap();
    let Change::Append(line) = restarted.change().unwrap() else {
        panic!("Off must be durable")
    };
    let mut reopened = Journal::open_with_log(&snapshot, &line, &d.pins.service).unwrap();
    let mut m = local(&mut reopened);
    assert_eq!(m.active_attempt(), Some(&a));
    assert_eq!(m.status(&d.pins, NOW + 4), Status::RemovalPending);
    m.off().unwrap();
    assert!(m
        .refresh(&d.pins, NOW + 2, &phone, &peers, NOW + 4)
        .is_err());
    assert!(m.begin(&d.pins, NOW + 4).is_err());
    let false_ack = sign(&d.computer, &a.removal_ack()).unwrap();
    assert!(m.acknowledge_off(&d.pins, &false_ack).is_err());
    m.acknowledge_off(&d.pins, &sign(&d.phone, &a.removal_ack()).unwrap())
        .unwrap();
    assert_eq!(m.status(&d.pins, NOW + 5), Status::Off);
    assert!(m.begin(&d.pins, NOW + 5).is_err());
    let old = d.compare(&a);
    d.pins.list_revision += 1;
    let b = m.begin(&d.pins, NOW + 6).unwrap();
    assert!(m.confirm(&d.pins, &old.0, &old.1, &old.2, NOW + 6).is_err());
    m.cancel(b.id).unwrap();
    d.pins.list_revision -= 1;
    assert!(m.begin(&d.pins, NOW + 7).is_err());
}

#[test]
fn distributed_removal_requires_a_known_signer_and_the_correct_attempt() {
    let d = Devices::new();
    let mut journal = Journal::new();
    let mut m = local(&mut journal);
    let a = m.begin(&d.pins, NOW).unwrap();
    let (code, phone, pc) = d.compare(&a);
    let peer = &d.peers[0];
    let proof = sign(peer, &a.removal()).unwrap();
    assert!(m.remove_from_peer(&d.pins, d.pins.home, &proof).is_err());
    m.remove_from_peer(&d.pins, public(peer), &proof).unwrap();
    assert!(m.confirm(&d.pins, &code, &phone, &pc, NOW).is_err());
    let _b = d.match_computer(&mut m);
    assert!(m.remove_from_peer(&d.pins, public(peer), &proof).is_err());
}
