//! Disposable installed authority. Only the app-identity side of the broker
//! sees the number and token. The phone must still sign the right selection.
use super::*;
use apex_provenance::{
    alfred_membership::installed::{Ed25519KeyPair, Identity, KeyStore, Peer},
    verify,
};
use serde_json::{json, Value};
use tokio::time::sleep;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Case {
    Agree,
    Cancel,
    Later,
    Suspend,
    Off,
    Disconnect,
}

struct Keys {
    service: [u8; 32],
    link: Cell<Option<[u8; 32]>>,
}

impl KeyStore for Keys {
    fn service(&self, _: bool) -> Result<Ed25519KeyPair, String> {
        Ed25519KeyPair::from_seed_unchecked(&self.service).map_err(|_| "service".into())
    }
    fn link(&self, _: bool) -> Result<Ed25519KeyPair, String> {
        Ed25519KeyPair::from_seed_unchecked(&self.link.get().ok_or("retired")?)
            .map_err(|_| "link".into())
    }
    fn discard_link(&self) -> Result<(), String> {
        self.link.set(None);
        Ok(())
    }
}

const NONCE: &str = "0123456789abcdef0123456789abcdef";
const PC: &str = "/pc";

async fn run(case: Case) {
    let (mobile, pc) = tokio::join!(endpoint(), endpoint());
    let seed = || {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        seed
    };
    let keys = Keys {
        service: seed(),
        link: Cell::new(Some(seed())),
    };
    let authority = new_key().unwrap();
    let public = signing_identity(&authority);
    let phone = new_key().unwrap();
    let roots = Roots {
        phone: signing_identity(&phone),
        phone_endpoint: *mobile.id().as_bytes(),
        alfred: [7; 16],
        home: [8; 32],
    };
    let pd = Disk::default();
    let cd = Disk::default();
    let desktop = Desktop::default();
    let identity = {
        let store = cd.open(&public);
        let mut journal = store.lock().await;
        let request = json!({"op":"alfred_identity","nonce":NONCE,"dataDir":PC});
        let response = desktop
            .request(&mut journal, &authority, 1, Peer::Daemon, &request, &keys)
            .unwrap();
        let payload = verify(&public, &response).unwrap();
        serde_json::from_value::<Identity>(payload["identity"].clone()).unwrap()
    };
    let device = identity.computer(*pc.id().as_bytes()).unwrap();
    let service = ComputerService::open(&cd.journal(&public), 1, PC, device, &keys).unwrap();
    let p = pd.open(&roots.phone);
    let c = cd.open(&public);
    let (outbound, inbound) = dial(&mobile, &pc).await;
    let close = inbound.clone();
    let (tx, rx) = watch::channel(None::<String>);
    let choose = Native::Phone {
        local: Installation {
            uid: 1,
            folder: "/phone",
            roots,
            site: Site::Phone,
            signer: &phone,
        },
        device,
    }
    .check(outbound, &p, |displayed| {
        let mut rx = rx.clone();
        async move {
            if let Prompt::Choose { challenges, .. } = &displayed {
                let code = rx.wait_for(Option::is_some).await.unwrap().clone().unwrap();
                assert!(challenges.contains(&code));
                return Ok(Gesture {
                    displayed,
                    action: Action::Choose(code),
                });
            }
            pending().await
        }
    });
    let check = Native::Computer {
        service: &service,
        roots,
    }
    .check_desktop(inbound, &c, &desktop, public);
    let request = |peer, req: Value| {
        let (c, desktop, authority, keys) = (&c, &desktop, &authority, &keys);
        async move {
            let mut store = c.lock().await;
            let signed = desktop.request(&mut store, authority, 1, peer, &req, keys)?;
            verify(&public, &signed)
        }
    };
    let state = || async {
        let msg = json!({"op":"alfred_state","nonce":NONCE,"dataDir":PC});
        let result = request(Peer::App, msg).await.unwrap();
        assert_eq!(result["kind"], "alfred.state.v1");
        assert_eq!(result["nonce"], NONCE);
        result["state"].clone()
    };
    let prompt = |step: &'static str| async move {
        loop {
            let view = state().await["prompt"].clone();
            if view["step"] == step {
                return view;
            }
            sleep(Duration::from_millis(5)).await;
        }
    };
    let answer = |view: &Value, action: &str| {
        json!({
            "op":"alfred_answer","dataDir":PC,"nonce":NONCE,"prompt":view,"action":action
        })
    };
    let app = async {
        let number = prompt("show-number").await;
        let id = number["attemptId"].as_str().unwrap().to_owned();
        let bytes: Vec<_> = (0..32)
            .step_by(2)
            .map(|i| u8::from_str_radix(&id[i..i + 2], 16).unwrap())
            .collect();
        let off = json!({"op":"alfred_off","nonce":NONCE,"dataDir":PC,"attemptId":bytes});
        assert!(request(
            Peer::Daemon,
            json!({"op":"alfred_state","dataDir":PC,"nonce":NONCE})
        )
        .await
        .is_err());
        assert!(request(Peer::App, answer(&number, "yes")).await.is_err());
        // A state read can reach the broker while the phone selection
        // waits for the journal. Do not close the sheet between stages.
        let mut held = c.lock().await;
        tx.send(Some(number["code"].as_str().unwrap().into()))
            .unwrap();
        sleep(Duration::from_millis(60)).await;
        let query = json!({"op":"alfred_state","dataDir":PC,"nonce":NONCE});
        let signed = desktop
            .request(&mut held, &authority, 1, Peer::App, &query, &keys)
            .unwrap();
        let polled = verify(&public, &signed).unwrap();
        assert!(
            polled["state"]["prompt"] == number,
            "missing prompt during transition"
        );
        if case == Case::Later {
            let later = answer(&number, "later");
            desktop
                .request(&mut held, &authority, 1, Peer::App, &later, &keys)
                .unwrap();
            return (later, off);
        }
        drop(held);
        let confirm = prompt("confirm").await;
        assert_ne!(number["token"], confirm["token"]);
        assert_eq!(number["code"], confirm["code"]);
        assert_eq!(confirm["attemptId"], id);
        assert!(request(Peer::App, answer(&number, "later")).await.is_err());
        assert!(request(Peer::Daemon, answer(&confirm, "no")).await.is_err());
        let mut changed = confirm.clone();
        changed["phone"] = json!("0".repeat(64));
        assert!(request(Peer::App, answer(&changed, "no")).await.is_err());
        let yes = answer(&confirm, "yes");
        assert!(request(Peer::App, yes.clone()).await.is_err());
        match case {
            Case::Suspend => {
                use apex_provenance::alfred_membership::roster::Target;
                let notice = p
                    .lock()
                    .await
                    .with_replica(1, "/phone", roots, Site::Phone, |r| {
                        r.removal_request(Target::Home, &phone)
                    })
                    .unwrap();
                c.lock()
                    .await
                    .with_replica(1, PC, roots, Site::Computer(device), |r| r.observe(notice))
                    .unwrap();
                assert!(request(Peer::App, answer(&confirm, "no")).await.is_err());
                assert!(state().await["prompt"].is_null());
            }
            Case::Disconnect => close.close(ABORT.into(), b""),
            Case::Off => {
                request(Peer::App, off.clone()).await.unwrap();
                assert!(keys.link.get().is_none());
                assert_eq!(state().await["attemptId"], id);
            }
            Case::Agree => {
                sleep(Duration::from_millis(510)).await;
                assert_eq!(
                    request(Peer::App, yes.clone()).await.unwrap()["kind"],
                    "alfred.answered.v1"
                );
            }
            _ => {
                request(Peer::App, answer(&confirm, "no")).await.unwrap();
            }
        }
        (yes, off)
    };
    let (left, right, (yes, off)) = tokio::join!(choose, check, app);
    assert!(state().await["prompt"].is_null());
    assert!(request(Peer::App, yes).await.is_err());
    match case {
        Case::Agree | Case::Cancel | Case::Later => {
            left.unwrap();
            right.unwrap();
        }
        _ => {
            assert!(left.is_err() && right.is_err());
        }
    }
    let joined = case == Case::Agree;
    let mut stored = cd.journal(&public);
    assert_eq!(
        stored
            .alfred_replica(1, PC, roots, Site::Computer(device))
            .unwrap()
            .target(device.service)
            .is_some(),
        joined
    );
    if joined || case == Case::Off {
        if joined {
            assert_eq!(state().await["phase"], "matched");
        }
        request(Peer::App, off.clone()).await.unwrap();
        let reopened = cd.open(&public);
        let mut journal = reopened.lock().await;
        let reboot = Desktop::default();
        reboot
            .request(&mut journal, &authority, 1, Peer::App, &off, &keys)
            .unwrap();
        let query = json!({"op":"alfred_state","dataDir":PC,"nonce":NONCE});
        let response = reboot
            .request(&mut journal, &authority, 1, Peer::App, &query, &keys)
            .unwrap();
        let final_state = verify(&public, &response).unwrap()["state"].clone();
        assert_eq!(final_state, state().await);
        assert_eq!(
            final_state["phase"],
            if joined { "removalPending" } else { "off" }
        );
        assert!(keys.link.get().is_none());
    }
}

#[tokio::test]
async fn installed_app_can_decline_disconnect_or_turn_off_mid_check() {
    for case in [
        Case::Cancel,
        Case::Disconnect,
        Case::Off,
        Case::Later,
        Case::Suspend,
    ] {
        timeout(Duration::from_secs(20), run(case)).await.unwrap();
    }
}

#[cfg(all(target_os = "macos", not(feature = "apexdriver-preview")))]
#[tokio::test]
async fn installed_mac_answer_joins_once_then_off_survives_restart() {
    timeout(Duration::from_secs(20), run(Case::Agree))
        .await
        .unwrap();
}
