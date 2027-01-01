use super::*;
use crate::{new_key, Change};
use challenge::PendingMatch;
use serde::de::DeserializeOwned;

mod reads;

const NOW: u64 = 1_800_000_000_000;
const FOLDER: &str = "/synthetic";
const BINDING: Key = [11; 32];

fn public(key: &Ed25519KeyPair) -> Key {
    key.public_key().as_ref().try_into().unwrap()
}

fn wire<T: Serialize + DeserializeOwned>(message: &T) -> T {
    serde_json::from_slice(&serde_json::to_vec(message).unwrap()).unwrap()
}

struct Node {
    roots: Roots,
    site: Site,
    key: Ed25519KeyPair,
    link: Ed25519KeyPair,
    journal: Journal,
}

impl Node {
    fn new(roots: Roots, site: Site, key: Ed25519KeyPair) -> Self {
        Self {
            roots,
            site,
            key,
            link: new_key().unwrap(),
            journal: Journal::new(),
        }
    }

    fn computer(roots: Roots) -> Self {
        let key = new_key().unwrap();
        let link = new_key().unwrap();
        let site = Site::Computer(Computer {
            service: public(&key),
            endpoint: public(&new_key().unwrap()),
            link: public(&link),
        });
        Self {
            roots,
            site,
            key,
            link,
            journal: Journal::new(),
        }
    }

    fn device(&self) -> Computer {
        let Site::Computer(d) = self.site else {
            panic!()
        };
        d
    }

    fn rotate_link(&mut self) {
        self.link = new_key().unwrap();
        self.site = Site::Computer(Computer {
            link: public(&self.link),
            ..self.device()
        });
    }

    fn open(&mut self) -> Replica<'_> {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)
            .unwrap()
    }

    fn restart(&mut self) {
        self.journal = Journal::open(
            &serde_json::to_vec(&self.journal).unwrap(),
            &public(&self.key),
        )
        .unwrap();
    }

    fn proposal(&mut self, phone: &mut Self) -> Join {
        let d = self.device();
        let (attempt, pins) = self.open().begin(NOW).unwrap();
        let other = phone.open().pins_for(d).unwrap();
        let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins).unwrap()).unwrap();
        let right = PendingMatch::begin(Side::Phone, attempt.binding(&other).unwrap()).unwrap();
        let commit = left.commitment();
        let left = left.lock(right.commitment()).unwrap();
        let right = right.lock(commit).unwrap();
        let reveal = left.reveal();
        let local = left.finish(right.reveal()).unwrap();
        let selection = attempt
            .selection(&other, right.finish(reveal).unwrap(), &local.digits())
            .unwrap();
        let choice = sign(&phone.key, &selection).unwrap();
        let confirmation = attempt.confirmation(&pins, &local, &choice, NOW).unwrap();
        let pressed = sign(&self.key, &confirmation).unwrap();
        self.open().confirm(&local, &choice, &pressed, NOW).unwrap();
        self.restart();
        wire(&self.open().join_request().unwrap())
    }

    fn enroll(&mut self, phone: &mut Self) -> Commit {
        let join = self.proposal(phone);
        let entry = phone.publish(join).unwrap();
        self.catch_up(phone);
        entry
    }

    fn publish(&mut self, join: Join) -> Result<Commit, String> {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)?
            .accept_join(join, &self.key, NOW)
    }

    fn leave(&mut self, notice: Removal) -> Commit {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)
            .unwrap()
            .accept_removal(notice, &self.key, NOW)
            .unwrap()
    }

    fn remove(&mut self, target: Target) -> Result<Removal, String> {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)?
            .removal_request(target, &self.key)
    }

    fn receipt(&mut self, head: Head) -> Receipt {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)
            .unwrap()
            .receipt(head, &self.key)
            .unwrap()
    }

    fn attest(&mut self, at: u64) -> Result<(Key, Signed), String> {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)?
            .attest(at, &self.key, at)
    }

    fn catch_up(&mut self, source: &mut Self) {
        loop {
            let head = self.open().head();
            let Some(entry) = source.open().successor(head).unwrap().map(wire) else {
                break;
            };
            assert_eq!(self.open().apply(entry, NOW).unwrap(), Applied::Changed);
        }
    }

    fn answer(&mut self, challenge: &Challenge, binding: Key) -> Result<(Response, Link), String> {
        self.journal
            .alfred_replica(501, FOLDER, self.roots, self.site)?
            .answer_link(
                self.roots.home,
                binding,
                challenge,
                &self.key,
                &self.link,
                NOW,
            )
    }

    fn connect(&mut self, home: &mut Self) -> (Link, Link) {
        let pending = home
            .open()
            .start_link(self.device().endpoint, BINDING, NOW)
            .unwrap();
        let (response, local) = self.answer(&wire(pending.challenge()), BINDING).unwrap();
        let remote = home
            .open()
            .finish_link(pending, wire(&response), NOW)
            .unwrap();
        (local, remote)
    }
}

fn setup() -> (Node, Node, Node, Node) {
    let phone = new_key().unwrap();
    let home = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        phone: public(&phone),
        home: public(&home),
        phone_endpoint: public(&new_key().unwrap()),
    };
    (
        Node::new(roots, Site::Phone, phone),
        Node::new(roots, Site::Home, home),
        Node::computer(roots),
        Node::computer(roots),
    )
}

fn renew(phone: &mut Node, home: &mut Node, computers: &mut [&mut Node]) -> Renewal {
    home.catch_up(phone);
    let mut signatures = vec![phone.attest(NOW).unwrap()];
    for machine in computers.iter_mut() {
        machine.catch_up(phone);
        signatures.push(machine.attest(NOW).unwrap());
    }
    let renewal = Renewal {
        issued: NOW,
        signatures,
    };
    for node in computers.iter_mut().map(|n| &mut **n).chain([phone, home]) {
        node.open().renew(wire(&renewal), NOW).unwrap();
    }
    renewal
}

#[test]
fn joins_sync_through_an_untrusted_relay_and_preserve_an_earlier_match() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    let first = mac.enroll(&mut phone);
    let service = mac.device().service;
    let id = mac.open().target(service).unwrap();
    let renewal = renew(&mut phone, &mut home, &mut [&mut mac]);
    let (local, _) = mac.connect(&mut home);
    pc.catch_up(&mut home);
    let second = pc.enroll(&mut phone);
    home.catch_up(&mut phone);
    mac.catch_up(&mut home);
    mac.restart();
    assert_eq!(mac.open().target(service), Some(id));
    let host = mac.roots.home;
    assert!(mac.open().check_link(&local, host, BINDING, NOW).is_err());
    assert!(mac.open().renew(renewal, NOW).is_err());
    let mut missing = Renewal {
        issued: NOW,
        signatures: vec![phone.attest(NOW).unwrap(), mac.attest(NOW).unwrap()],
    };
    assert!(mac.open().renew(missing.clone(), NOW).is_err());
    missing.signatures.push(mac.attest(NOW).unwrap());
    assert!(mac.open().renew(missing, NOW).is_err());
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    mac.connect(&mut home);
    pc.connect(&mut home);
    assert_eq!(phone.open().apply(second, NOW).unwrap(), Applied::Duplicate);
    assert_eq!(pc.open().apply(first, NOW).unwrap(), Applied::Duplicate);
}

#[test]
fn off_before_join_delivery_stays_off_and_requires_each_recipients_own_receipt() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    mac.enroll(&mut phone);
    pc.catch_up(&mut phone);
    let join = pc.proposal(&mut phone);
    let snapshot = serde_json::to_vec(&pc.journal).unwrap();
    pc.open().off().unwrap();
    let Change::Append(log) = pc.journal.change().unwrap() else {
        panic!("Off was not journaled")
    };
    pc.journal = Journal::open_with_log(&snapshot, &log, &public(&pc.key)).unwrap();
    let target = pc.open().awaiting_off().unwrap();
    assert!(pc.remove(target).is_err());
    let committed = phone.publish(join.clone()).unwrap();
    phone.publish(join).unwrap();
    pc.catch_up(&mut phone);
    assert!(pc.attest(NOW).is_err());
    let notice = pc.remove(target).unwrap();
    pc.restart();
    assert_eq!(pc.open().awaiting_off(), Some(target));
    let entry = phone.leave(wire(&notice));
    let removal = phone.open().head();
    phone.leave(notice.clone());
    for node in [&mut home, &mut mac, &mut pc] {
        node.catch_up(&mut phone);
    }
    assert_eq!(pc.open().awaiting_off(), None);
    assert_eq!(phone.open().awaiting(removal).unwrap().len(), 3);
    let mut forged = json!(home.receipt(removal));
    forged["by"] = json!(pc.device().service);
    assert!(phone
        .open()
        .record_receipt(serde_json::from_value(forged).unwrap())
        .is_err());
    for node in [&mut home, &mut mac] {
        let ack = node.receipt(removal);
        phone.open().record_receipt(wire(&ack)).unwrap();
        phone.open().record_receipt(ack).unwrap();
    }
    phone.restart();
    assert_eq!(
        phone.open().awaiting(removal).unwrap(),
        BTreeSet::from([pc.device().service])
    );
    let _lost = pc.receipt(removal);
    assert_eq!(pc.open().apply(committed, NOW).unwrap(), Applied::Duplicate);
    assert!(pc.open().begin(NOW).is_err());
    pc.rotate_link();
    pc.enroll(&mut phone);
    pc.restart();
    let (earlier, removed) = pc.open().removal_history().next().unwrap();
    assert_eq!(removed, target);
    assert_ne!(earlier, pc.open().head());
    phone.open().record_receipt(pc.receipt(earlier)).unwrap();
    assert!(phone.open().awaiting(removal).unwrap().is_empty());
    pc.open().observe(notice).unwrap();
    assert_eq!(pc.open().apply(entry, NOW).unwrap(), Applied::Duplicate);
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    pc.connect(&mut home);
}

#[test]
fn concurrent_join_cannot_erase_a_pending_removal_in_either_order() {
    for notice_first in [true, false] {
        let (mut phone, mut home, mut mac, mut pc) = setup();
        mac.enroll(&mut phone);
        renew(&mut phone, &mut home, &mut [&mut mac]);
        pc.catch_up(&mut phone);
        let service = mac.device().service;
        let target = mac.open().target(service).unwrap();
        let notice = mac.remove(target).unwrap();
        let entry = pc.enroll(&mut phone);
        if notice_first {
            home.open().observe(wire(&notice)).unwrap();
        }
        home.open().apply(entry, NOW).unwrap();
        home.open().observe(wire(&notice)).unwrap();
        home.restart();
        assert_eq!(home.open().removals().len(), 1);
        let new = Renewal {
            issued: NOW,
            signatures: vec![phone.attest(NOW).unwrap(), pc.attest(NOW).unwrap()],
        };
        assert!(home.open().renew(new, NOW).is_err());
        phone.leave(notice);
        renew(&mut phone, &mut home, &mut [&mut pc]);
        assert!(home.open().removals().is_empty());
        pc.connect(&mut home);
    }
}

#[test]
fn wrong_signatures_expired_changes_missing_parent_and_forks_fail_closed() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    let join = mac.proposal(&mut phone);
    let mut wrong = join.clone();
    wrong.decisions[1] = wrong.decisions[0].clone();
    assert!(phone.publish(wrong).is_err());
    let mut wrong = join.clone();
    wrong.device.link = pc.device().link;
    assert!(phone.publish(wrong).is_err());
    assert!(phone
        .journal
        .alfred_replica(501, FOLDER, phone.roots, phone.site)
        .unwrap()
        .accept_join(join.clone(), &phone.key, NOW + CHECK_MS)
        .is_err());
    let empty = phone.journal.clone();
    let first = phone.publish(join).unwrap();
    mac.catch_up(&mut phone);
    let current = phone.journal.clone();
    phone.journal = empty;
    let fork = pc.enroll(&mut phone);
    phone.journal = current;
    let second = phone
        .remove(Target::Computer(
            mac.open().join_request().unwrap().attempt.id,
        ))
        .unwrap();
    let second = phone.leave(second);
    assert!(home.open().apply(second, NOW).is_err());
    assert!(home.open().apply(first.clone(), NOW - 1).is_err());
    home.open().apply(first, NOW).unwrap();
    let mut fake = json!(fork);
    fake["seal"]["signature"] = json!("");
    assert!(home
        .open()
        .apply(serde_json::from_value(fake).unwrap(), NOW)
        .is_err());
    assert!(home.open().pins_for(pc.device()).is_ok());
    home.restart();
    pc.restart();
    assert!(pc.open().successor(home.open().head()).is_err());
    let root = home.open().head_at(0).unwrap();
    let alternate = pc.open().successor(root).unwrap().unwrap().clone();
    assert_eq!(
        home.open().apply(alternate, NOW).unwrap(),
        Applied::Conflict
    );
    home.restart();
    assert!(home.open().pins_for(pc.device()).is_err());
    assert_eq!(home.open().current_until(NOW).unwrap(), None);
}

#[test]
fn withdrawal_before_delivery_consumes_the_slot_without_adding_the_computer() {
    let (mut phone, mut home, mut mac, _) = setup();
    let late = mac.proposal(&mut phone);
    mac.open().off().unwrap();
    mac.rotate_link();
    mac.restart();
    let withdrawal = mac
        .journal
        .alfred_replica(501, FOLDER, mac.roots, mac.site)
        .unwrap()
        .withdrawal(&mac.key)
        .unwrap();
    let mut unrelated = json!(withdrawal);
    unrelated["original"]["decisions"][0]["signature"] = json!("");
    assert!(phone
        .journal
        .alfred_replica(501, FOLDER, phone.roots, phone.site)
        .unwrap()
        .accept_withdrawal(serde_json::from_value(unrelated).unwrap(), &phone.key, NOW)
        .is_err());
    assert_eq!(phone.open().head().revision, 0);
    for _ in 0..2 {
        phone
            .journal
            .alfred_replica(501, FOLDER, phone.roots, phone.site)
            .unwrap()
            .accept_withdrawal(wire(&withdrawal), &phone.key, NOW + CHECK_MS)
            .unwrap();
    }
    assert!(phone.publish(late).is_err());
    for replica in [&mut home, &mut mac] {
        let head = replica.open().head();
        let skipped = phone.open().successor(head).unwrap().map(wire).unwrap();
        replica.open().apply(skipped, NOW + CHECK_MS).unwrap();
        assert!(replica.open().view().members.is_empty());
    }
    assert!(mac.open().awaiting_off().is_none());

    assert!(mac.open().begin(NOW + CHECK_MS).is_ok());
}

#[test]
fn link_needs_both_keys_the_pinned_transport_and_the_same_live_list_on_each_use() {
    let (mut phone, mut home, mut mac, pc) = setup();
    mac.enroll(&mut phone);
    let endpoint = mac.device().endpoint;
    let host = home.roots.home;
    home.catch_up(&mut phone);
    assert!(home.open().start_link(endpoint, BINDING, NOW).is_err());
    renew(&mut phone, &mut home, &mut [&mut mac]);
    assert!(home
        .open()
        .start_link(pc.device().endpoint, BINDING, NOW)
        .is_err());
    let pending = home.open().start_link(endpoint, BINDING, NOW).unwrap();
    let (wrong, _) = mac.answer(pending.challenge(), [22; 32]).unwrap();
    assert!(home.open().finish_link(pending, wrong, NOW).is_err());
    let pending = home.open().start_link(endpoint, BINDING, NOW).unwrap();
    let (response, _) = mac.answer(pending.challenge(), BINDING).unwrap();
    let other = home.open().start_link(endpoint, BINDING, NOW).unwrap();
    assert!(home
        .open()
        .finish_link(other, wire(&response), NOW)
        .is_err());
    assert!(home
        .open()
        .finish_link(pending, response, NOW + 30_000)
        .is_err());
    let pending = home.open().start_link(endpoint, BINDING, NOW).unwrap();
    let mut local = mac
        .journal
        .alfred_replica(501, FOLDER, mac.roots, mac.site)
        .unwrap();
    assert!(local
        .answer_link(
            [23; 32],
            BINDING,
            pending.challenge(),
            &mac.key,
            &mac.link,
            NOW
        )
        .is_err());
    assert!(local
        .answer_link(host, BINDING, pending.challenge(), &pc.key, &mac.link, NOW)
        .is_err());
    assert!(local
        .answer_link(host, BINDING, pending.challenge(), &mac.key, &pc.link, NOW)
        .is_err());
    let (local, remote) = mac.connect(&mut home);
    mac.open().check_link(&local, host, BINDING, NOW).unwrap();
    home.open()
        .check_link(&remote, endpoint, BINDING, NOW)
        .unwrap();
    assert!(home
        .open()
        .check_link(&remote, endpoint, [10; 32], NOW)
        .is_err());
    mac.open().off().unwrap();
    assert!(mac.open().check_link(&local, host, BINDING, NOW).is_err());
    let off = mac.open().awaiting_off().unwrap();
    let notice = mac.remove(off).unwrap();
    home.open().observe(notice).unwrap();
    assert!(home
        .open()
        .check_link(&remote, endpoint, BINDING, NOW)
        .is_err());
}

#[test]
fn withheld_removal_and_clock_changes_cannot_renew_or_revive_a_link() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    mac.enroll(&mut phone);
    pc.catch_up(&mut phone);
    pc.enroll(&mut phone);
    let old = renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    let (local, remote) = mac.connect(&mut home);
    let endpoint = mac.device().endpoint;
    let later = NOW + FRESH_MS;
    pc.open().off().unwrap();
    assert!(pc.attest(later).is_err());
    assert!(home.attest(later).is_err());
    let mut partial = Renewal {
        issued: later,
        signatures: vec![phone.attest(later).unwrap(), mac.attest(later).unwrap()],
    };
    partial
        .signatures
        .push(old.signatures.last().unwrap().clone());
    assert!(home.open().renew(partial, later).is_err());
    home.open()
        .check_link(&remote, endpoint, BINDING, later - 1)
        .unwrap();
    assert!(home
        .open()
        .check_link(&remote, endpoint, BINDING, later)
        .is_err());
    home.restart();
    assert!(home.open().renew(old.clone(), NOW).is_err());
    assert!(home.open().start_link(endpoint, BINDING, NOW).is_err());
    let host = mac.roots.home;
    assert!(mac
        .open()
        .check_link(&local, host, BINDING, NOW - 1)
        .is_err());
    mac.restart();
    assert_eq!(mac.open().current_until(NOW).unwrap(), None);
    assert!(mac.open().renew(old, NOW).is_err());
}

#[test]
fn generic_access_different_installations_and_mixed_keys_do_not_count() {
    let (mut phone, mut home, mut mac, pc) = setup();
    mac.enroll(&mut phone);
    let roots = mac.roots;
    let mut device = pc.device();
    device.endpoint = mac.device().link;
    assert!(phone.open().pins_for(device).is_err());
    assert!(mac
        .journal
        .alfred_replica(501, FOLDER, roots, pc.site)
        .is_err());
    assert!(mac
        .journal
        .alfred_replica(
            501,
            FOLDER,
            Roots {
                home: [5; 32],
                ..roots
            },
            mac.site
        )
        .is_err());
    assert!(mac
        .journal
        .alfred_replica(501, FOLDER, roots, Site::Home)
        .is_err());
    for trusted in [false, true] {
        assert!(mac
            .journal
            .read_document(501, FOLDER, ROSTER, trusted)
            .is_err());
        assert!(mac
            .journal
            .write_document(501, FOLDER, ROSTER, 1, json!({}), trusted)
            .is_err());
    }
    home.catch_up(&mut phone);
    let target = home.open().target(mac.device().service).unwrap();
    assert!(home.remove(target).is_err());
    let key = document_key(501, FOLDER, ROSTER).unwrap();
    let doc = &mut home.journal.documents.get_mut(&key).unwrap().value;
    doc["log"][0]["seal"]["signature"] = json!("corrupt");
    assert!(home
        .journal
        .alfred_replica(501, FOLDER, roots, home.site)
        .is_err());
}

#[test]
fn removing_the_home_or_phone_stops_every_link_after_replay() {
    for target in [Target::Home, Target::Phone] {
        let (mut phone, mut home, mut mac, pc) = setup();
        mac.enroll(&mut phone);
        renew(&mut phone, &mut home, &mut [&mut mac]);
        let notice = mac.remove(target).unwrap();
        phone.leave(notice);
        for node in [&mut home, &mut mac] {
            node.catch_up(&mut phone);
            node.restart();
            assert!(node.open().suspension_peers().is_empty());
            assert_eq!(node.open().current_until(NOW).unwrap(), None);
            assert!(node.open().pins_for(pc.device()).is_err());
        }
    }
}

#[test]
fn older_pending_notices_survive_removal_of_the_signer_without_granting_new_authority() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    mac.enroll(&mut phone);
    pc.catch_up(&mut phone);
    pc.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    let target = phone.open().target(pc.device().service).unwrap();
    let signer = phone.open().target(mac.device().service).unwrap();
    let pending = mac.remove(target).unwrap();
    home.open().observe(pending.clone()).unwrap();
    let notice = phone.remove(signer).unwrap();
    phone.leave(notice);
    home.catch_up(&mut phone);
    home.restart();
    assert_eq!(home.open().removals().len(), 1);
    assert!(phone.open().observe(pending).is_err());
    let replacement = phone.remove(target).unwrap();
    home.open().observe(replacement.clone()).unwrap();
    home.restart();
    let pending = home.open().removals().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(json!(pending[0]), json!(replacement));
    phone.leave(replacement);
    home.catch_up(&mut phone);
    assert!(home.open().removals().is_empty());
}

#[test]
fn delayed_renewal_uses_its_own_deadline_and_the_last_observed_expiry_time() {
    let hour = 3_600_000;
    for (issue, wake, receive, accepted) in [(23, 25, 25, true), (25, 80, 30, false)] {
        let (mut phone, mut home, mut mac, _) = setup();
        mac.enroll(&mut phone);
        renew(&mut phone, &mut home, &mut [&mut mac]);
        let issued = NOW + issue * hour;
        let proof = Renewal {
            issued,
            signatures: vec![phone.attest(issued).unwrap(), mac.attest(issued).unwrap()],
        };
        assert_eq!(home.open().current_until(NOW + wake * hour).unwrap(), None);
        home.restart();
        assert_eq!(
            home.open().renew(proof, NOW + receive * hour).is_ok(),
            accepted
        );
    }
}

#[test]
fn signed_messages_follow_an_unbroken_agreement_across_unrelated_changes_only() {
    let (mut phone, mut home, mut mac, mut pc) = setup();
    let before = phone.open().head();
    mac.enroll(&mut phone);
    let issued = mac.open().head();
    let service = mac.device().service;
    pc.catch_up(&mut phone);
    pc.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    let original = home.open().work_routes(NOW).unwrap().1[&service];
    let check = |node: &mut Node, at_home, head| {
        node.open()
            .check_message_origin(original, head, at_home, NOW)
    };
    check(&mut home, true, issued).unwrap();
    check(&mut mac, false, issued).unwrap();
    assert!(check(&mut phone, false, issued).is_err());
    assert!(check(&mut pc, false, issued).is_err());
    assert!(check(&mut mac, true, issued).is_err());
    assert!(check(&mut home, true, before).is_err());
    assert!(check(
        &mut home,
        true,
        Head {
            digest: [0; 32],
            ..issued
        }
    )
    .is_err());

    let notice = mac.remove(Target::Computer(original.agreement)).unwrap();
    home.open().observe(notice.clone()).unwrap();
    assert!(check(&mut home, true, issued).is_err());
    phone.leave(notice);
    mac.catch_up(&mut phone);
    mac.rotate_link();
    mac.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut mac, &mut pc]);
    home.restart();
    assert!(check(&mut home, true, issued).is_err());
    assert!(check(&mut mac, false, issued).is_err());
    let fresh = home.open().work_routes(NOW).unwrap().1[&service];
    let latest = home.open().head();
    home.open()
        .check_message_origin(fresh, latest, true, NOW)
        .unwrap();
}

#[test]
fn home_suspension_peers_follow_verified_membership_without_granting_work() {
    let (mut phone, mut home, mut pc, mut other) = setup();
    assert!(home.open().suspension_peers().is_empty());
    pc.enroll(&mut phone);
    home.catch_up(&mut phone);
    let peer = pc.device().endpoint;
    assert_eq!(home.open().suspension_peers(), BTreeSet::from([peer]));
    assert!(home.open().work_routes(NOW).is_err());
    assert!(phone.open().suspension_peers().is_empty());
    assert!(pc.open().suspension_peers().is_empty());

    let target = home.open().target(pc.device().service).unwrap();
    pc.open().off().unwrap();
    let notice = pc.remove(target).unwrap();
    home.open().observe(wire(&notice)).unwrap();
    other.catch_up(&mut phone);
    other.enroll(&mut phone);
    home.catch_up(&mut phone);
    home.restart();
    assert_eq!(
        home.open().suspension_peers(),
        BTreeSet::from([peer, other.device().endpoint])
    );
    assert_eq!(home.open().removals().len(), 1);
    phone.leave(notice);
    home.catch_up(&mut phone);
    assert_eq!(
        home.open().suspension_peers(),
        BTreeSet::from([other.device().endpoint])
    );
    assert!(home.open().work_routes(NOW).is_err());
}

#[test]
fn home_recovery_retires_saved_renewal_even_when_starting_behind_the_clock() {
    let (mut phone, mut home, mut pc, _) = setup();
    pc.enroll(&mut phone);
    let old = renew(&mut phone, &mut home, &mut [&mut pc]);
    assert!(pc.open().begin_home_recovery(NOW).is_err());
    assert!(home.open().begin_home_recovery(NOW - 1).is_err());
    home.restart();
    assert_eq!(home.open().current_until(NOW).unwrap(), None);
    assert!(home.open().renew(old, NOW).is_err());
    home.open().begin_home_recovery(NOW).unwrap();
    home.open().begin_home_recovery(NOW).unwrap();
    let at = NOW + 1;
    let renewal = Renewal {
        issued: at,
        signatures: vec![phone.attest(at).unwrap(), pc.attest(at).unwrap()],
    };
    home.open().renew(renewal, at).unwrap();
    assert!(home.open().current_until(at).unwrap().is_some());
}

#[test]
fn home_dispatch_and_memory_evidence_survive_restart_and_list_recovery() {
    let (mut phone, mut home, mut pc, _) = setup();
    pc.enroll(&mut phone);
    renew(&mut phone, &mut home, &mut [&mut pc]);
    let seal = [51; 32];
    let send = [52; 32];
    assert!(pc.open().reserve_reply("a", send, NOW).is_err());
    assert!(phone
        .open()
        .protect_withdrawal(seal, &BTreeSet::from([1]))
        .is_err());
    home.open().reserve_reply("a", send, NOW).unwrap();
    for i in [1, 2, 1] {
        home.open()
            .protect_withdrawal(seal, &BTreeSet::from([i]))
            .unwrap();
    }
    home.restart();
    assert!(home.open().reserve_reply("a", send, NOW).is_err());
    home.open().reserve_reply("b", [53; 32], NOW).unwrap();
    home.open().begin_home_recovery(NOW).unwrap();
    home.restart();
    let r = home.open();
    r.require_settled_replies("a", &BTreeSet::from([send]))
        .unwrap();
    assert!(r
        .require_settled_replies("b", &BTreeSet::from([send]))
        .is_err());
    assert!(r.require_settled_replies("a", &BTreeSet::new()).is_err());
    assert_eq!(r.withdrawn_count(), 2);
    assert!(r.require_withdrawals(seal, None).is_err());
    assert!(r
        .require_withdrawals(seal, Some(&BTreeSet::from([1])))
        .is_err());
    r.require_withdrawals(seal, Some(&BTreeSet::from([1, 2, 3])))
        .unwrap();
}
