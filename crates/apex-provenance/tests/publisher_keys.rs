//! The list of keys that sign Linux releases; see publisher_keys.rs, which
//! every build runs.
#[path = "../publisher_keys.rs"]
mod publisher_keys;

use base64::Engine;
use publisher_keys::check;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;

fn text(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn real(seed: u8) -> String {
    text(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap().public_key().as_ref())
}

#[test]
fn the_committed_list_passes() {
    check(&serde_json::from_str(include_str!("../linux-publisher-keys.json")).unwrap()).unwrap();
}

#[test]
fn every_real_key_passes() {
    for seed in 0..=255 {
        check(&json!({"stable": [real(seed)], "nightly": []})).unwrap();
    }
}

#[test]
fn a_key_for_both_channels_or_listed_twice_stops_the_build() {
    let (one, two) = (real(1), real(2));
    check(&json!({"stable": [one, two], "nightly": [real(3)]})).unwrap();
    let error = check(&json!({"stable": [one], "nightly": [two, one]})).unwrap_err();
    assert!(error.contains("listed for stable and for nightly"), "{error}");
    assert!(check(&json!({"stable": [one, one], "nightly": []})).is_err());
}

#[test]
fn what_is_not_a_key_stops_the_build() {
    let point = |y: u8| { let mut bytes = [0u8; 32]; bytes[0] = y; text(&bytes) };
    // A y of 2 is on no point of the curve, 0 and 1 are on points that prove
    // nothing, and the last is one more than the field holds.
    let too_large: Vec<u8> = [vec![0xee], vec![0xff; 30], vec![0x7f]].concat();
    let eight = [0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef, 0x98, 0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88, 0x6d, 0x53, 0xfc, 0x05];
    for wrong in [point(2), point(0), point(1), text(&too_large), text(&eight), text(&[7u8; 31]), real(1).replace('=', ""), format!("{}\n", real(1)), "not a key".into(), String::new()] {
        assert!(check(&json!({"stable": [wrong], "nightly": []})).is_err(), "{wrong}");
    }
    assert!(check(&json!({"stable": []})).is_err());
    assert!(check(&json!({"stable": [1], "nightly": []})).is_err());
    // About half of all wrong bytes are on no point either.
    let passed = (0..200u8).filter(|i| check(&json!({"stable": [text(&std::array::from_fn::<u8, 32, _>(|at| i.wrapping_mul(31).wrapping_add(at as u8 * 7)))], "nightly": []})).is_ok()).count();
    assert!((50..150).contains(&passed), "{passed}");
}
