use super::*;
use serde_json::json;

const ID: &str = "c8ef4aa8-e9d8-4b36-b803-84875cc19953";

fn local(v: &DeckViewer, now: Instant, request: Value) -> Result<Value, String> {
    v.desktop("app", serde_json::from_value(request).unwrap(), now)
}
fn phone(v: &DeckViewer, now: Instant, request: Value) -> Result<Value, String> {
    v.phone("user", "device", serde_json::from_value(request).unwrap(), now)
}
fn setup(now: Instant) -> DeckViewer {
    let v = DeckViewer::default();
    v.open("app", ID.into(), now).unwrap();
    phone(&v, now, json!({"kind":"ask"})).unwrap();
    v
}
fn accept(v: &DeckViewer, now: Instant) {
    local(v, now, json!({"kind":"decide","controls":false,"allow":true})).unwrap();
}
fn poll() -> Value {
    json!({"kind":"poll","id":ID})
}
fn tick() -> Value {
    json!({"kind":"tick"})
}
fn controls() -> Value {
    json!({"kind":"controls","id":ID})
}
fn action() -> Value {
    json!({"kind":"act","id":ID,"frame":3,"action":"scrollDown"})
}
fn frame(index: u64) -> Value {
    json!({"kind":"frame","frame":index,"jpeg":STANDARD.encode([255u8,216,255,218,255,217])})
}

#[test]
fn only_the_two_consented_connections_can_view_or_steer_one_exact_frame() {
    let now = Instant::now();
    let v = setup(now);
    assert!(v.open("second", ID.into(), now).is_err());
    assert!(v.desktop("second", DesktopRequest::Tick, now).is_err());
    assert!(v.phone("other", "device", PhoneRequest::Ask, now).is_err());
    assert!(v.phone("user", "other-device", serde_json::from_value(poll()).unwrap(), now).is_err());
    assert_eq!(local(&v, now, tick()).unwrap()["endpoint"], "device");
    assert!(local(&v, now, frame(1)).is_err());
    assert!(phone(&v, now, controls()).is_err());
    assert!(phone(&v, now, action()).is_err());
    accept(&v, now);
    assert!(phone(&v, now, controls()).is_err());
    assert!(local(&v, now, json!({"kind":"frame","frame":1,"jpeg":"untrusted"})).is_err());
    assert!(local(&v, now, json!({"kind":"frame","frame":1,"jpeg":"A".repeat(300_000)})).is_err());
    local(&v, now, frame(1)).unwrap();
    assert!(phone(&v, now, json!({"kind":"poll","id":"stale"})).is_err());
    assert_eq!(phone(&v, now, poll()).unwrap()["jpeg"], frame(1)["jpeg"]);
    assert!(local(&v, now, frame(2)).is_err());
    assert!(phone(&v, now, poll()).unwrap()["jpeg"].is_null());
    assert!(phone(&v, now, controls()).is_err());
    local(&v, now, frame(2)).unwrap();
    phone(&v, now, poll()).unwrap();
    phone(&v, now, controls()).unwrap();
    assert_eq!(phone(&v, now, action()).unwrap()["reason"], "controls_required");
    local(&v, now, json!({"kind":"decide","controls":true,"allow":true})).unwrap();
    local(&v, now, frame(3)).unwrap();
    assert_eq!(phone(&v, now, action()).unwrap()["reason"], "frame_changed");
    assert_eq!(phone(&v, now, poll()).unwrap()["frame"], 3);
    assert_eq!(phone(&v, now, json!({"kind":"act","id":ID,"frame":1,"action":"tasks"})).unwrap()["reason"], "frame_changed");
    let retired = json!({"kind":"act","id":ID,"frame":3,"action":"tasks"});
    assert_eq!(phone(&v, now, retired).unwrap(), json!({"accepted":false,"reason":"unsupported"}));
    assert_eq!(phone(&v, now, action()).unwrap()["accepted"], true);
    assert_eq!(phone(&v, now, action()).unwrap()["reason"], "frame_changed");
    assert_eq!(local(&v, now, tick()).unwrap()["action"], "scrollDown");
    assert!(local(&v, now, tick()).unwrap()["action"].is_null());
    assert!(serde_json::from_value::<PhoneRequest>(json!({"kind":"act","id":ID,"frame":2,"action":"type"})).is_err());
    assert!(
        serde_json::from_value::<PhoneRequest>(json!({"kind":"act","id":ID,"frame":2,"action":"chat","text":"x"})).is_err()
    );
}

#[test]
fn loss_of_either_peer_denial_or_timeout_discards_the_frame_and_session() {
    let now = Instant::now();
    for end in ["user", "app", "denied", "timeout", "local-stop", "phone-stop"] {
        let v = setup(now);
        if end != "denied" {
            accept(&v, now);
            local(&v, now, frame(1)).unwrap();
        }
        match end {
            "denied" => {
                local(&v, now, json!({"kind":"decide","controls":false,"allow":false})).unwrap();
            }
            "timeout" => {
                assert!(local(&v, now + Duration::from_secs(9), tick()).is_err());
            }
            "local-stop" => {
                local(&v, now, json!({"kind":"stop"})).unwrap();
            }
            "phone-stop" => {
                phone(&v, now, json!({"kind":"stop","id":ID})).unwrap();
            }
            _ => v.closed(end),
        }
        assert!(phone(&v, now, poll()).is_err());
        assert!(local(&v, now, tick()).is_err());
        v.open("new-app", ID.into(), now).unwrap();
        assert!(phone(&v, now, poll()).is_err());
    }
}

#[test]
fn input_permission_expires_before_the_absolute_viewing_limit_even_with_live_polls() {
    let now = Instant::now();
    let v = setup(now);
    accept(&v, now);
    local(&v, now, frame(1)).unwrap();
    phone(&v, now, poll()).unwrap();
    phone(&v, now, controls()).unwrap();
    local(&v, now, json!({"kind":"decide","controls":true,"allow":true})).unwrap();
    for second in 1..300 {
        let at = now + Duration::from_secs(second);
        if second == 59 {
            local(&v, at, frame(2)).unwrap();
        }
        if second == 60 {
            let refusal = phone(&v, at, json!({"kind":"act","id":ID,"frame":2,"action":"tasks"})).unwrap();
            assert_eq!(refusal, json!({"accepted":false,"reason":"controls_required"}));
            assert_eq!(phone(&v, at, action()).unwrap(), refusal);
            assert!(local(&v, at, tick()).unwrap()["action"].is_null());
        }
        local(&v, at, tick()).unwrap();
        let message = phone(&v, at, poll()).unwrap();
        assert_eq!(message["controls"], second < 60);
    }
    assert!(phone(&v, now + Duration::from_secs(300), poll()).is_err());
}
