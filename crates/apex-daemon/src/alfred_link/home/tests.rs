use super::*;
use crate::{
    devices::tests::{folder, id, Folder},
    trust_host,
};
use apex_provenance::{alfred_membership::roster::signing_identity, new_key, sign};

fn trust(path: &Path, epoch: &str) {
    let record = json!({"trusted":true,"epoch":epoch});
    files::write_private(&path.join(trust_host::FILE), &record.to_string()).unwrap();
}

pub(super) fn server() -> (Folder, Devices, SecretKey) {
    let folder = folder();
    trust(&folder.0, "first");
    let devices = Devices::open(&folder.0);
    devices.add(&id(4), "Synthetic", false).unwrap();
    (folder, devices, SecretKey::generate())
}

pub(super) fn roots(endpoint: &SecretKey, phone: Key) -> Roots {
    Roots {
        alfred: [1; 16],
        home: *endpoint.public().as_bytes(),
        phone,
        phone_endpoint: [4; 32],
    }
}

fn login() -> Login {
    Login::checked([5; 32], [5; 32], [6; 32]).unwrap()
}

#[test]
fn adoption_is_idempotent_on_restart_and_refuses_a_second_list() {
    let (folder, devices, endpoint) = server();
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let login = login();
    let begin = login.begin(&devices, &endpoint, pins).unwrap();
    let approval = sign(
        &phone,
        &begin.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    let result = begin.finish(approval).unwrap();
    let recovered = recover(&Devices::open(&folder.0), &endpoint, pins, [5; 32]).unwrap();
    assert_eq!(result.signature, recovered.signature);
    assert_eq!(
        verify(&pins.home, &result).unwrap()["kind"],
        "alfred.home.accepted.v1"
    );
    let before = std::fs::read(folder.0.join(FILE)).unwrap();
    for candidate in [
        pins,
        Roots {
            alfred: [2; 16],
            ..pins
        },
    ] {
        let begin = login.begin(&devices, &endpoint, candidate).unwrap();
        let approval = sign(
            &phone,
            &begin
                .challenge()
                .verify_on_phone(&login, candidate)
                .unwrap(),
        )
        .unwrap();
        assert!(begin.finish(approval).is_err());
        assert_eq!(std::fs::read(folder.0.join(FILE)).unwrap(), before);
    }
    assert!(recover(&devices, &endpoint, pins, [7; 32]).is_err());
    assert!(recover(&devices, &SecretKey::generate(), pins, [5; 32]).is_err());
    devices.revoke(&id(4)).unwrap();
    assert!(recover(&devices, &endpoint, pins, [5; 32]).is_err());
    devices.add(&id(4), "Restored", true).unwrap();
    assert!(recover(&devices, &endpoint, pins, [5; 32]).is_err());
}

#[test]
fn the_phone_decision_cannot_cross_signins_or_pairing_revisions() {
    let (folder, devices, endpoint) = server();
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let login = login();
    assert!(Login::checked([5; 32], [4; 32], [6; 32]).is_err());
    let other = Login::checked([5; 32], [5; 32], [7; 32]).unwrap();
    assert!(login.begin(&devices, &SecretKey::generate(), pins).is_err());
    let pending = login.begin(&devices, &endpoint, pins).unwrap();
    assert!(pending.challenge().verify_on_phone(&other, pins).is_err());
    let choice = sign(
        &phone,
        &pending.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    let fresh = login.begin(&devices, &endpoint, pins).unwrap();
    assert!(fresh.finish(choice.clone()).is_err());
    devices.revoke(&id(4)).unwrap();
    devices.add(&id(4), "Restored", true).unwrap();
    assert!(pending.finish(choice).is_err());
    assert!(!folder.0.join(FILE).exists());
}

#[test]
fn changed_trust_and_invalid_saved_state_stop_adoption() {
    let (folder, devices, endpoint) = server();
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let login = login();
    let pending = login.begin(&devices, &endpoint, pins).unwrap();
    let choice = sign(
        &phone,
        &pending.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    trust(&folder.0, "next");
    assert!(pending.finish(choice).is_err());
    assert!(login.begin(&devices, &endpoint, pins).is_err());
    trust(&folder.0, "first");
    let pending = login.begin(&devices, &endpoint, pins).unwrap();
    let choice = sign(
        &phone,
        &pending.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    files::write_private(&folder.0.join(FILE), "truncated").unwrap();
    assert!(pending.finish(choice).is_err());
    assert_eq!(
        std::fs::read_to_string(folder.0.join(FILE)).unwrap(),
        "truncated"
    );
}

#[test]
fn expired_login_or_unrelated_approval_never_establishes_a_home() {
    let (folder, devices, endpoint) = server();
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let mut login = login();
    let pending = login.begin(&devices, &endpoint, pins).unwrap();
    let forged = sign(
        &new_key().unwrap(),
        &pending.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    assert!(pending.finish(forged).is_err());
    login.started -= Duration::from_millis(TTL);
    assert!(login.begin(&devices, &endpoint, pins).is_err());
    assert!(!folder.0.join(FILE).exists());
}

#[test]
fn two_registries_cannot_replace_one_another_at_publication() {
    let (folder, devices, endpoint) = server();
    let other = Devices::open(&folder.0);
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let second = Roots {
        alfred: [2; 16],
        ..pins
    };
    let login = login();
    let race = std::sync::Barrier::new(2);
    let finish = |registry: &Devices, roots| {
        let pending = login.begin(registry, &endpoint, roots).unwrap();
        let approval = sign(
            &phone,
            &pending.challenge().verify_on_phone(&login, roots).unwrap(),
        )
        .unwrap();
        race.wait();
        pending.finish(approval).is_ok()
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(|| finish(&devices, pins));
        let next = finish(&other, second);
        assert_ne!(first.join().unwrap(), next);
        assert_eq!(recover(&devices, &endpoint, second, [5; 32]).is_ok(), next);
        assert_ne!(recover(&devices, &endpoint, pins, [5; 32]).is_ok(), next);
    });
}

#[test]
fn stale_handle_cannot_finish_after_a_second_registry_revokes() {
    let (folder, devices, endpoint) = server();
    let phone = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&phone));
    let login = login();
    let pending = login.begin(&devices, &endpoint, pins).unwrap();
    let approval = sign(
        &phone,
        &pending.challenge().verify_on_phone(&login, pins).unwrap(),
    )
    .unwrap();
    Devices::open(&folder.0).revoke(&id(4)).unwrap();
    assert!(pending.finish(approval).is_err());
    assert!(!folder.0.join(FILE).exists());
}
