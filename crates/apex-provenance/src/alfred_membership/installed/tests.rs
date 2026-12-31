use super::*;
use crate::{new_key, Change};
use std::cell::Cell;

const FOLDER: &str = "/computer";
const NONCE: &str = "0123456789abcdef0123456789abcdef";

struct Keys {
    service: Vec<u8>,
    link: Vec<u8>,
    reads: Cell<u32>,
    retired: Cell<bool>,
}

fn private() -> Vec<u8> {
    Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .unwrap()
        .as_ref()
        .to_vec()
}

impl Keys {
    fn new() -> Self {
        Self {
            service: private(),
            link: private(),
            reads: Cell::new(0),
            retired: Cell::new(false),
        }
    }
}

impl KeyStore for Keys {
    fn service(&self, _: bool) -> Result<Ed25519KeyPair, String> {
        self.reads.set(self.reads.get() + 1);
        Ed25519KeyPair::from_pkcs8(&self.service).map_err(|_| "No service key".into())
    }
    fn link(&self, _: bool) -> Result<Ed25519KeyPair, String> {
        self.reads.set(self.reads.get() + 1);
        Ed25519KeyPair::from_pkcs8(&self.link).map_err(|_| "No link key".into())
    }
    fn discard_link(&self) -> Result<(), String> {
        self.retired.set(true);
        Ok(())
    }
}

// Stateless broker calls simulate a new process on every request.
fn dispatch(
    journal: &mut Journal,
    authority: &Ed25519KeyPair,
    uid: u32,
    peer: Peer,
    request: &Value,
    keys: &Keys,
    save: impl FnOnce(&mut Journal) -> Result<(), String>,
) -> Result<Signed, String> {
    Desktop::default().dispatch(journal, authority, uid, peer, request, keys, save)
}

fn request() -> Value {
    json!({"op":"alfred_identity","nonce":NONCE,"dataDir":FOLDER})
}

fn off(id: [u8; 16]) -> Value {
    json!({"op":"alfred_off","nonce":NONCE,"dataDir":FOLDER,"attemptId":id})
}

fn setup() -> (Journal, Ed25519KeyPair, Keys, Identity) {
    let mut j = Journal::new();
    let authority = new_key().unwrap();
    let keys = Keys::new();
    let response = dispatch(
        &mut j,
        &authority,
        1,
        Peer::Daemon,
        &request(),
        &keys,
        |_| Ok(()),
    )
    .unwrap();
    let identity =
        verify_identity(&signing_identity(&authority), &response, 1, FOLDER, NONCE).unwrap();
    (j, authority, keys, identity)
}

#[test]
fn roles_and_projections_are_closed() {
    let keys = Keys::new();
    let mut j = Journal::new();
    let authority = new_key().unwrap();
    assert!(Peer::authenticated(false, false).is_err());
    assert!(Peer::authenticated(true, true).is_err());
    for (peer, value) in [
        (Peer::App, request()),
        (Peer::Daemon, off([1; 16])),
        (
            Peer::Daemon,
            json!({"op":"alfred_identity","nonce":NONCE,"dataDir":FOLDER,"uid":1}),
        ),
        (
            Peer::Daemon,
            json!({"op":"alfred_identity","nonce":NONCE,"dataDir":"/other/../computer"}),
        ),
        (
            Peer::Daemon,
            json!({"op":"alfred_identity","nonce":"","dataDir":FOLDER}),
        ),
        (
            Peer::Daemon,
            json!({"op":"alfred_sign","nonce":NONCE,"dataDir":FOLDER}),
        ),
        (
            Peer::App,
            json!({"op":"alfred_approve","nonce":NONCE,"dataDir":FOLDER}),
        ),
    ] {
        assert!(dispatch(&mut j, &authority, 1, peer, &value, &keys, |_| panic!()).is_err());
    }
    assert_eq!(keys.reads.get(), 0);
    assert!(matches!(j.change().unwrap(), Change::None));
    assert!(j.read_document(1, FOLDER, INSTALLATION, true).is_err());
    assert!(j
        .write_document(1, FOLDER, INSTALLATION, 0, json!({}), true)
        .is_err());
}

#[test]
fn identity_binds_service_scope_challenge_and_authority() {
    let (mut j, authority, mut keys, expected) = setup();
    let public = signing_identity(&authority);
    let response = dispatch(
        &mut j,
        &authority,
        1,
        Peer::Daemon,
        &request(),
        &keys,
        |_| panic!(),
    )
    .unwrap();
    assert_eq!(
        verify_identity(&public, &response, 1, FOLDER, NONCE).unwrap(),
        expected
    );
    assert!(verify_identity(&public, &response, 2, FOLDER, NONCE).is_err());
    assert!(verify_identity(&public, &response, 1, "/other", NONCE).is_err());
    assert!(verify_identity(&public, &response, 1, FOLDER, &"a".repeat(32)).is_err());
    assert!(verify_identity(&[1; 32], &response, 1, FOLDER, NONCE).is_err());
    assert!(expected.computer(expected.link).is_err());
    let saved = serde_json::to_vec(&j).unwrap();
    let mut j = Journal::open(&saved, &public).unwrap();
    keys.link = private();
    assert!(dispatch(
        &mut j,
        &authority,
        1,
        Peer::Daemon,
        &request(),
        &keys,
        |_| panic!()
    )
    .is_err());
    assert_eq!(serde_json::to_vec(&j).unwrap(), saved);
}

#[test]
fn offline_off_checks_the_exact_attempt_and_survives_a_lost_receipt_without_keys() {
    let (mut j, authority, mut keys, identity) = setup();
    let device = identity.computer([7; 32]).unwrap();
    assert!(ComputerService::open(&j, 1, FOLDER, device, &keys).is_ok());
    assert!(ComputerService::open(&j, 2, FOLDER, device, &keys).is_err());
    assert!(ComputerService::open(
        &j,
        1,
        FOLDER,
        Computer {
            link: [8; 32],
            ..device
        },
        &keys
    )
    .is_err());
    let roots = roster::Roots {
        alfred: [1; 16],
        home: [2; 32],
        phone: [3; 32],
        phone_endpoint: [4; 32],
    };
    let (attempt, _) = j
        .alfred_replica(1, FOLDER, roots, roster::Site::Computer(device))
        .unwrap()
        .begin(1_800_000_000_000)
        .unwrap();
    j.committed();
    keys.service.clear();
    keys.link.clear();
    let reads = keys.reads.get();
    assert!(dispatch(
        &mut j,
        &authority,
        1,
        Peer::App,
        &off([0; 16]),
        &keys,
        |_| panic!()
    )
    .is_err());
    assert!(matches!(j.change().unwrap(), Change::None));
    let mut bytes = Vec::new();
    assert!(dispatch(
        &mut j,
        &authority,
        1,
        Peer::App,
        &off(attempt.id),
        &keys,
        |next| {
            assert!(!keys.retired.get());
            bytes = serde_json::to_vec(next).unwrap();
            Err("lost receipt".into())
        }
    )
    .is_err());
    assert!(!keys.retired.get());
    let mut j = Journal::open(&bytes, &signing_identity(&authority)).unwrap();
    dispatch(
        &mut j,
        &authority,
        1,
        Peer::App,
        &off(attempt.id),
        &keys,
        |_| panic!(),
    )
    .unwrap();
    assert!(keys.retired.get());
    assert!(dispatch(
        &mut j,
        &authority,
        1,
        Peer::Daemon,
        &request(),
        &keys,
        |_| panic!()
    )
    .is_err());
    assert!(j
        .alfred_replica(1, FOLDER, roots, roster::Site::Computer(device))
        .unwrap()
        .begin(1_800_000_000_001)
        .is_err());
    assert_eq!(keys.reads.get(), reads);
    assert!(matches!(
        j.alfred_membership(1, FOLDER).unwrap().record,
        Record::Cancelled { .. }
    ));
}

#[test]
fn signed_departure_retires_the_installed_key_and_recovery_retries_disposal() {
    use roster::enrollment::{Action, Enrollment, Installation, Prompt, Store};
    let (j, authority, keys, identity) = setup();
    let phone = new_key().unwrap();
    let roots = roster::Roots {
        alfred: [1; 16],
        home: [2; 32],
        phone: signing_identity(&phone),
        phone_endpoint: [4; 32],
    };
    let device = identity.computer([7; 32]).unwrap();
    let now = 1_800_000_000_000;
    let service = ComputerService::open(&j, 1, FOLDER, device, &keys).unwrap();
    let mut computer = service
        .connect(roots, roots.phone_endpoint, [1; 32])
        .unwrap();
    let mut mobile = Enrollment::connect(
        Installation {
            uid: 1,
            folder: "/phone",
            roots,
            site: roster::Site::Phone,
            signer: &phone,
        },
        device,
        device.endpoint,
        [1; 32],
    )
    .unwrap();
    let mut pc_bytes = vec![];
    let mut phone_bytes = vec![];
    let mut c = Store::new(j, |j| {
        pc_bytes = serde_json::to_vec(j).unwrap();
        Ok(())
    })
    .unwrap();
    let mut p = Store::new(Journal::new(), |j| {
        phone_bytes = serde_json::to_vec(j).unwrap();
        Ok(())
    })
    .unwrap();
    let mut message = mobile.start(&mut p, now).unwrap();
    for _ in 0..2 {
        let reply = computer.receive(&mut c, message, now).unwrap().unwrap();
        message = mobile.receive(&mut p, reply, now).unwrap().unwrap();
    }
    computer.receive(&mut c, message, now).unwrap();
    let Some(Prompt::ShowNumber { attempt_id, code }) = computer.prompt(&mut c, now).unwrap()
    else {
        panic!()
    };
    let selected = mobile
        .decide(&mut p, attempt_id, Action::Choose(code), now)
        .unwrap();
    computer.receive(&mut c, selected, now).unwrap();
    let join = computer
        .decide(&mut c, attempt_id, Action::Yes, now)
        .unwrap();
    let updated = mobile.receive(&mut p, join, now).unwrap().unwrap();
    computer.receive(&mut c, updated, now).unwrap();
    let mut pj = Journal::open(&phone_bytes, &roots.phone).unwrap();
    let mut source = pj
        .alfred_replica(1, "/phone", roots, roster::Site::Phone)
        .unwrap();
    let removal = source
        .removal_request(roster::Target::Computer(attempt_id), &phone)
        .unwrap();
    let removed = source.accept_removal(removal.clone(), &phone, now).unwrap();

    // The computer can receive either the direct suspension or a later
    // committed list first. Both must retire its link without local UI.
    for notice_first in [true, false] {
        let public = signing_identity(&authority);
        let mut j = Journal::open(&pc_bytes, &public).unwrap();
        let mut replica = j
            .alfred_replica(1, FOLDER, roots, roster::Site::Computer(device))
            .unwrap();
        if notice_first {
            replica.observe(removal.clone()).unwrap();
        } else {
            replica.apply(removed.clone(), now).unwrap();
        }
        let mut reopened = Journal::open(&serde_json::to_vec(&j).unwrap(), &public).unwrap();
        keys.retired.set(false);
        ComputerService::open(&reopened, 1, FOLDER, device, &keys).unwrap();
        assert!(keys.retired.get());
        assert!(dispatch(
            &mut reopened,
            &authority,
            1,
            Peer::Daemon,
            &request(),
            &keys,
            |_| panic!()
        )
        .is_err());
    }
}

#[test]
fn partial_restore_of_reader_progress_cannot_create_another_installation() {
    let keys = Keys::new();
    let mut journal = Journal::new();
    let authority = new_key().unwrap();
    journal
        .store_document(
            document_key(1, FOLDER, CHECKPOINTS).unwrap(),
            0,
            json!({"owner":null,"entries":{}}),
        )
        .unwrap();
    journal.committed();
    let denial = dispatch(
        &mut journal,
        &authority,
        1,
        Peer::Daemon,
        &request(),
        &keys,
        |_| panic!(),
    );
    assert_eq!(
        denial.err().as_deref(),
        Some("Missing established Alfred installation")
    );
    assert_eq!(keys.reads.get(), 0);
    assert!(matches!(journal.change().unwrap(), Change::None));
}

#[test]
fn app_status_preserves_the_exact_off_retry_without_opening_private_keys() {
    check_app_status(crate::now_ms(), "pending");
}

#[test]
fn app_status_after_expiry_is_off_and_preserves_the_exact_retry() {
    check_app_status(crate::now_ms() - CHECK_MS, "off");
}

fn check_app_status(started: u64, phase: &str) {
    let (mut journal, authority, mut keys, identity) = setup();
    let desktop = Desktop::default();
    let device = identity.computer([7; 32]).unwrap();
    let roots = roster::Roots {
        alfred: [1; 16],
        home: [2; 32],
        phone: [3; 32],
        phone_endpoint: [4; 32],
    };
    let (attempt, _) = journal
        .alfred_replica(1, FOLDER, roots, roster::Site::Computer(device))
        .unwrap()
        .begin(started)
        .unwrap();
    journal.committed();
    let reads = keys.reads.get();
    keys.link.clear();
    keys.service.clear();
    let state = json!({"op":"alfred_state","dataDir":FOLDER,"nonce":NONCE});
    for (role, request) in [
        (Peer::Daemon, state.clone()),
        (
            Peer::App,
            json!({"op":"alfred_state","dataDir":FOLDER,"nonce":NONCE,"state":{}}),
        ),
        (
            Peer::App,
            json!({"op":"alfred_answer","dataDir":FOLDER,"nonce":NONCE,"prompt":null,"action":"later"}),
        ),
    ] {
        assert!(desktop
            .dispatch(
                &mut journal,
                &authority,
                1,
                role,
                &request,
                &keys,
                |_| panic!()
            )
            .is_err());
    }
    let read = |journal: &mut Journal, uid| {
        let response = Desktop::default()
            .dispatch(
                journal,
                &authority,
                uid,
                Peer::App,
                &state,
                &keys,
                |_| panic!(),
            )
            .unwrap();
        verify(&signing_identity(&authority), &response).unwrap()
    };
    let status = read(&mut journal, 1);
    assert!(matches!(journal.change().unwrap(), Change::None));
    let expected_id = attempt
        .id
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        status,
        json!({"domain":DOMAIN, "uid":1, "dataDir":FOLDER, "kind":"alfred.state.v1", "nonce":NONCE,
        "state":{"phase":phase,"attemptId":expected_id,"prompt":null}})
    );
    assert_eq!(
        read(&mut journal, 2)["state"],
        json!({"phase":"off","attemptId":null,"prompt":null})
    );
    let mut bytes = Vec::new();
    assert!(desktop
        .dispatch(
            &mut journal,
            &authority,
            1,
            Peer::App,
            &off(attempt.id),
            &keys,
            |next| {
                bytes = serde_json::to_vec(next).unwrap();
                Err("lost acknowledgement".into())
            }
        )
        .is_err());
    let mut journal = Journal::open(&bytes, &signing_identity(&authority)).unwrap();
    assert_eq!(
        read(&mut journal, 1)["state"],
        json!({"phase":"off","attemptId":expected_id,"prompt":null})
    );
    desktop
        .dispatch(
            &mut journal,
            &authority,
            1,
            Peer::App,
            &off(attempt.id),
            &keys,
            |_| panic!(),
        )
        .unwrap();
    assert_eq!(keys.reads.get(), reads);
    assert!(keys.retired.get());
}
