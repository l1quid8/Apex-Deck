use super::*;
use crate::new_key;
use std::{cell::RefCell, rc::Rc};

const NOW: u64 = 1_800_000_000_000;
const BINDING: Key = [9; 32];

fn wire(frame: &Frame) -> Frame {
    let bytes = serde_json::to_vec(frame).unwrap();
    assert!(bytes.len() < 32 * 1024);
    serde_json::from_slice(&bytes).unwrap()
}

struct Devices {
    roots: Roots,
    device: Computer,
    phone: Ed25519KeyPair,
    service: Ed25519KeyPair,
}

impl Devices {
    fn new() -> Self {
        let phone = new_key().unwrap();
        let service = new_key().unwrap();
        Self {
            roots: Roots {
                alfred: [1; 16],
                home: [2; 32],
                phone: signing_identity(&phone),
                phone_endpoint: [3; 32],
            },
            device: Computer {
                service: signing_identity(&service),
                endpoint: [4; 32],
                link: [5; 32],
            },
            phone,
            service,
        }
    }

    fn pair(&self) -> (Node<'_>, Node<'_>) {
        let phone = Node::new(
            Installation {
                uid: 1,
                folder: "/phone",
                roots: self.roots,
                site: Site::Phone,
                signer: &self.phone,
            },
            self.device,
            self.device.endpoint,
        );
        let computer = Node::new(
            Installation {
                uid: 1,
                folder: "/computer",
                roots: self.roots,
                site: Site::Computer(self.device),
                signer: &self.service,
            },
            self.device,
            self.roots.phone_endpoint,
        );
        (phone, computer)
    }
}

type Save = Box<dyn FnMut(&mut Journal) -> Result<(), String>>;
#[derive(Default)]
struct Disk {
    bytes: Vec<u8>,
    writes: usize,
    lose_ack: bool,
}

struct Node<'a> {
    check: Enrollment<'a>,
    disk: Rc<RefCell<Disk>>,
    store: Store<Save>,
    peer: Key,
}

impl<'a> Node<'a> {
    fn open(disk: Rc<RefCell<Disk>>, signer: &Ed25519KeyPair) -> Store<Save> {
        let journal = Journal::open(&disk.borrow().bytes, &signing_identity(signer)).unwrap();
        let save: Save = Box::new(move |j| {
            let mut disk = disk.borrow_mut();
            disk.bytes = serde_json::to_vec(j).unwrap();
            disk.writes += 1;
            if std::mem::take(&mut disk.lose_ack) {
                return Err("Lost acknowledgement".into());
            }
            Ok(())
        });
        Store::new(journal, save).unwrap()
    }

    fn new(local: Installation<'a>, device: Computer, peer: Key) -> Self {
        let disk = Rc::new(RefCell::new(Disk {
            bytes: serde_json::to_vec(&Journal::new()).unwrap(),
            ..Disk::default()
        }));
        Self {
            check: Enrollment::connect(local, device, peer, BINDING).unwrap(),
            store: Self::open(disk.clone(), local.signer),
            disk,
            peer,
        }
    }

    fn restart(&mut self) {
        let local = self.check.local;
        self.store = Self::open(self.disk.clone(), local.signer);
        self.check = Enrollment::connect(local, self.check.device, self.peer, [8; 32]).unwrap();
    }

    fn read<T>(&mut self, read: impl FnOnce(&Replica<'_>) -> T) -> T {
        self.store
            .transaction(|j| Ok(read(&self.check.local.open(j)?)))
            .unwrap()
    }
    fn send(&mut self, frame: Frame) -> Option<Frame> {
        self.check
            .receive(&mut self.store, wire(&frame), NOW)
            .unwrap()
    }
    fn prompt(&mut self) -> Option<Prompt> {
        self.check.prompt(&mut self.store, NOW).unwrap()
    }
    fn act(&mut self, action: Action) -> Frame {
        let id = self.prompt().unwrap().attempt_id();
        self.check.decide(&mut self.store, id, action, NOW).unwrap()
    }
    fn recovery(&mut self) -> Option<Frame> {
        self.check.recover(&mut self.store, NOW).unwrap()
    }
    fn off(&mut self) {
        self.store
            .off(self.check.local.uid, self.check.local.folder)
            .unwrap()
    }
}

fn compare(phone: &mut Node<'_>, pc: &mut Node<'_>) -> String {
    let start = phone.check.start(&mut phone.store, NOW).unwrap();
    let offer = pc.send(start).unwrap();
    let lock = phone.send(offer).unwrap();
    let reveal = pc.send(lock).unwrap();
    assert_eq!(pc.prompt(), None);
    let phone_reveal = phone.send(reveal).unwrap();
    assert!(pc.send(phone_reveal).is_none());
    let Some(Prompt::ShowNumber { code, attempt_id }) = pc.prompt() else {
        panic!()
    };
    let choices = phone.prompt();
    assert_eq!(choices, phone.prompt());
    let Some(Prompt::Choose {
        challenges,
        attempt_id: other,
    }) = choices
    else {
        panic!()
    };
    assert_eq!(attempt_id, other);
    assert!(challenges.contains(&code));
    code
}

fn select(phone: &mut Node<'_>, pc: &mut Node<'_>) -> Id {
    let digits = compare(phone, pc);
    let id = phone.prompt().unwrap().attempt_id();
    assert!(pc
        .check
        .decide(&mut pc.store, id, Action::Yes, NOW)
        .is_err());
    let selection = phone.act(Action::Choose(digits.clone()));
    assert_eq!(phone.prompt(), Some(Prompt::Waiting { attempt_id: id }));
    assert!(phone
        .check
        .decide(&mut phone.store, id, Action::Choose(digits.clone()), NOW)
        .is_err());
    assert!(pc.send(selection).is_none());
    assert_eq!(
        pc.prompt(),
        Some(Prompt::Confirm {
            attempt_id: id,
            code: digits
        })
    );
    id
}

#[test]
fn interrupted_start_and_stale_prompts_cannot_replace_a_fresh_check() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    let original = phone.check.start(&mut phone.store, NOW).unwrap();
    let offer = pc.send(wire(&original)).unwrap();
    let stale = phone.send(offer).unwrap();
    let mut earlier =
        Enrollment::connect(pc.check.local, devices.device, pc.peer, BINDING).unwrap();
    assert!(earlier.receive(&mut pc.store, original, NOW).is_err());
    phone.restart();
    pc.restart();
    assert!(matches!(pc.recovery(), Some(Frame::Cancel { .. })));
    assert!(phone.recovery().is_none());
    assert_eq!(pc.prompt(), None);
    compare(&mut phone, &mut pc);
    assert!(earlier.receive(&mut pc.store, stale, NOW).is_err());
    let id = phone.prompt().unwrap().attempt_id();
    let mut other =
        Enrollment::connect(phone.check.local, devices.device, phone.peer, [7; 32]).unwrap();
    other.start(&mut phone.store, NOW).unwrap();
    assert!(phone
        .check
        .decide(&mut phone.store, id, Action::Later, NOW)
        .is_err());
}

#[test]
fn wrong_number_none_later_and_no_consume_only_the_exact_check() {
    let devices = Devices::new();
    for action in [
        Action::NoneOfThese,
        Action::Later,
        Action::Choose(String::new()),
        Action::No,
    ] {
        let (mut phone, mut pc) = devices.pair();
        if action == Action::No {
            select(&mut phone, &mut pc);
            assert!(phone.send(pc.act(action)).is_none());
        } else {
            let digits = compare(&mut phone, &mut pc);
            let Some(Prompt::Choose {
                attempt_id,
                challenges,
            }) = phone.prompt()
            else {
                panic!()
            };
            assert!(phone
                .check
                .decide(
                    &mut phone.store,
                    [0; 16],
                    Action::Choose(digits.clone()),
                    NOW
                )
                .is_err());
            let action = if matches!(action, Action::Choose(_)) {
                Action::Choose(challenges.into_iter().find(|c| c != &digits).unwrap())
            } else {
                action
            };
            let cancel = phone.act(action);
            assert!(phone
                .check
                .decide(&mut phone.store, attempt_id, Action::Choose(digits), NOW)
                .is_err());
            assert!(pc.send(wire(&cancel)).is_none());
            assert!(pc.send(cancel).is_none());
        }
        assert_eq!(phone.prompt(), None);
        assert_eq!(pc.prompt(), None);
        assert_eq!(phone.read(|r| r.head().revision), 0);
        assert!(pc.read(|r| r.join_request().is_err()));
    }
}

#[test]
fn two_decisions_and_duplicate_delivery_survive_lost_ack_and_reopen() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    let id = select(&mut phone, &mut pc);
    pc.disk.borrow_mut().lose_ack = true;
    assert!(pc
        .check
        .decide(&mut pc.store, id, Action::Yes, NOW)
        .is_err());
    assert!(pc.store.off(1, "/computer").is_err());
    pc.restart();
    phone.restart();
    assert!(phone.recovery().is_none());
    assert_eq!(phone.prompt(), Some(Prompt::Waiting { attempt_id: id }));
    let join = pc.recovery().unwrap();
    phone.disk.borrow_mut().lose_ack = true;
    assert!(phone
        .check
        .receive(&mut phone.store, wire(&join), NOW)
        .is_err());
    phone.restart();
    let writes = phone.disk.borrow().writes;
    let update = phone.send(wire(&join)).unwrap();
    assert_eq!(
        serde_json::to_value(&update).unwrap(),
        serde_json::to_value(phone.send(join).unwrap()).unwrap()
    );
    assert_eq!(phone.disk.borrow().writes, writes);
    assert!(pc.send(wire(&update)).is_none());
    assert!(pc.send(update).is_none());
    assert_eq!(
        pc.read(|r| r.target(devices.device.service)),
        Some(Target::Computer(id))
    );
    assert_eq!(pc.read(|r| r.head()), phone.read(|r| r.head()));
    assert!(pc.read(|r| r.state.renewal.is_none()));
    assert!(pc
        .check
        .decide(&mut pc.store, id, Action::Yes, NOW)
        .is_err());
}

#[test]
fn phone_cancellation_persists_and_retires_a_crossed_confirmation() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    select(&mut phone, &mut pc);
    let join = pc.act(Action::Yes);
    phone.act(Action::Cancel);
    phone.restart();
    pc.restart();
    assert!(matches!(
        phone.send(wire(&join)),
        Some(Frame::Cancel { .. })
    ));
    let cancel = phone.recovery().unwrap();
    let withdrawal = pc.send(cancel).unwrap();
    let update = phone.send(withdrawal).unwrap();
    assert!(pc.send(update).is_none());
    assert!(matches!(phone.send(join), Some(Frame::Update(_))));
    assert_eq!(phone.read(|r| r.head().revision), 1);
    assert_eq!(phone.read(|r| r.target(devices.device.service)), None);
    assert_eq!(pc.read(|r| r.awaiting_off()), None);
}

#[test]
fn offline_off_supersedes_prompts_and_reconciles_both_sides_of_an_unacknowledged_join() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    let id = select(&mut phone, &mut pc);
    pc.off();
    assert!(pc
        .check
        .decide(&mut pc.store, id, Action::Yes, NOW)
        .is_err());
    for committed in [false, true] {
        let (mut phone, mut pc) = devices.pair();
        let id = select(&mut phone, &mut pc);
        let join = pc.act(Action::Yes);
        if committed {
            phone.send(join).unwrap();
        }
        pc.off();
        pc.restart();
        assert_eq!(pc.read(|r| r.awaiting_off()), Some(Target::Computer(id)));
        let withdrawal = pc.recovery().unwrap();
        let reply = phone.send(withdrawal).unwrap();
        pc.send(reply);
        if committed {
            pc.restart();
            assert_eq!(pc.read(|r| r.awaiting_off()), Some(Target::Computer(id)));
            let remove = pc.recovery().unwrap();
            let removal = phone.send(remove).unwrap();
            let receipt = pc.send(wire(&removal)).unwrap();
            pc.restart();
            let repeat = pc.send(removal).unwrap();
            phone.send(receipt);
            phone.send(repeat);
            assert_eq!(
                phone.read(|r| r.awaiting(r.head()).unwrap()),
                BTreeSet::from([devices.roots.home])
            );
        }
        assert_eq!(pc.read(|r| r.awaiting_off()), None);
        assert_eq!(phone.read(|r| r.target(devices.device.service)), None);
    }
}

#[test]
fn pins_roles_binding_and_local_time_are_independent_of_the_wire() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    let start = phone.check.start(&mut phone.store, NOW).unwrap();
    let local = pc.check.local;
    assert!(Enrollment::connect(local, devices.device, devices.device.endpoint, BINDING).is_err());
    assert!(Enrollment::connect(local, devices.device, pc.peer, [0; 32]).is_err());
    assert!(Enrollment::connect(
        Installation {
            signer: &devices.phone,
            ..local
        },
        devices.device,
        pc.peer,
        BINDING
    )
    .is_err());
    assert!(Enrollment::connect(
        Installation {
            site: Site::Home,
            ..local
        },
        devices.device,
        pc.peer,
        BINDING
    )
    .is_err());
    let mut wrong = Enrollment::connect(local, devices.device, pc.peer, [7; 32]).unwrap();
    assert!(wrong.receive(&mut pc.store, wire(&start), NOW).is_err());
    let mut changed = local;
    changed.roots.home = [7; 32];
    let mut wrong = Enrollment::connect(changed, devices.device, pc.peer, BINDING).unwrap();
    assert!(wrong.receive(&mut pc.store, wire(&start), NOW).is_err());
    for now in [NOW - 1, NOW + CHECK_MS] {
        assert!(pc.check.receive(&mut pc.store, wire(&start), now).is_err());
    }
    assert_eq!(pc.disk.borrow().writes, 0);
    let mut offer = pc.send(start).unwrap();
    let Frame::Offer {
        ref mut commitment, ..
    } = offer
    else {
        panic!()
    };
    commitment.digest[0] ^= 1;
    assert!(phone.check.receive(&mut phone.store, offer, NOW).is_err());
    let (mut phone, mut pc) = devices.pair();
    let id = select(&mut phone, &mut pc);
    assert!(pc
        .check
        .decide(&mut pc.store, id, Action::Yes, NOW + CHECK_MS)
        .is_err());
    assert!(pc.read(|r| r.join_request().is_err()));
}

#[test]
fn typed_frames_reject_pins_buttons_and_generic_commands() {
    for value in [
        json!({"kind":"choose","body":{"choice":"yes"}}),
        json!({"kind":"start","body":{"sequence":1,"issued":NOW,"proof":{"payload":"","signature":""},"roots":{}}}),
        json!({"kind":"reveal","body":{"side":"Computer","binding":[0],"random":[0]}}),
        json!({"cmd":"personal_send"}),
    ] {
        assert!(serde_json::from_value::<Frame>(value).is_err());
    }
}

#[test]
fn an_expired_or_superseded_selection_does_not_leave_the_computer_stuck_matched() {
    let devices = Devices::new();
    for expired in [true, false] {
        let (mut phone, mut pc) = devices.pair();
        select(&mut phone, &mut pc);
        let join = pc.act(Action::Yes);
        if !expired {
            // Drop cancellation, then replace the phone's one current slot.
            phone.act(Action::Cancel);
            phone.restart();
            phone.check.start(&mut phone.store, NOW).unwrap();
        }
        phone.restart();
        pc.restart();
        let now = if expired { NOW + CHECK_MS } else { NOW };
        let cancel = phone
            .check
            .receive(&mut phone.store, wire(&join), now)
            .unwrap()
            .unwrap();
        assert!(matches!(cancel, Frame::Cancel { .. }));
        let withdraw = pc
            .check
            .receive(&mut pc.store, cancel, now)
            .unwrap()
            .unwrap();
        let update = phone
            .check
            .receive(&mut phone.store, withdraw, now)
            .unwrap()
            .unwrap();
        pc.check.receive(&mut pc.store, update, now).unwrap();
        assert_eq!(phone.read(|r| r.target(devices.device.service)), None);
        assert_eq!(pc.read(|r| r.awaiting_off()), None);
        assert!(pc.read(|r| r.join_request().is_err()));
    }
}

#[test]
fn service_restart_before_yes_releases_the_waiting_phone_without_another_selection() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    select(&mut phone, &mut pc);
    pc.restart();
    let cancelled = pc.recovery().unwrap();
    assert!(matches!(cancelled, Frame::Cancel { .. }));
    phone.send(cancelled);
    assert!(phone.prompt().is_none());
    phone.restart();
    pc.restart();
    compare(&mut phone, &mut pc);
}

#[test]
fn offline_off_before_yes_releases_waiting_phone_even_after_both_restart() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    select(&mut phone, &mut pc);
    pc.off();
    pc.restart();
    phone.restart();
    let cancel = pc.recovery().unwrap();
    assert!(matches!(cancel, Frame::Cancel { .. }));
    phone.send(cancel);
    phone.restart();
    assert!(matches!(phone.recovery(), Some(Frame::Cancel { .. })));
    assert!(phone.prompt().is_none());
}

#[test]
fn direct_enrollment_can_only_remove_its_own_agreement() {
    let devices = Devices::new();
    let (mut phone, mut pc) = devices.pair();
    select(&mut phone, &mut pc);
    let change = phone.send(pc.act(Action::Yes)).unwrap();
    pc.send(change);
    let notice = pc
        .store
        .transaction(|j| {
            pc.check
                .local
                .open(j)?
                .removal_request(Target::Phone, &devices.service)
        })
        .unwrap();
    assert!(phone
        .check
        .receive(&mut phone.store, Frame::Remove(Box::new(notice)), NOW)
        .is_err());
    assert_eq!(phone.read(|r| r.head().revision), 1);
}
