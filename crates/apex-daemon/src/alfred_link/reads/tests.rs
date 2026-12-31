use super::*;
use apex_provenance::{
    alfred_membership::{
        challenge::{PendingMatch, Side},
        roster::{signing_identity, Computer, Renewal, Roots, Site, Target},
    },
    new_key, sign, Journal,
};
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode};

mod archive;

async fn endpoint() -> Endpoint {
    endpoint_with(iroh::endpoint::QuicTransportConfig::default()).await
}

async fn endpoint_with(config: iroh::endpoint::QuicTransportConfig) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .transport_config(config)
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![ALPN.to_vec(), crate::remote::ALPN.to_vec()])
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap()
}

async fn dial(phone: &Endpoint, server: &Endpoint, alpn: &[u8]) -> (Connection, Connection) {
    let addr = EndpointAddr::new(server.id()).with_ip_addr(server.bound_sockets()[0]);
    let (reader, machine) = tokio::time::timeout(super::super::WAIT, async {
        tokio::join!(phone.connect(addr, alpn), async {
            server.accept().await.unwrap().await
        })
    })
    .await
    .unwrap();
    (reader.unwrap(), machine.unwrap())
}

fn denied(gate: &mut Gate, roster: &mut Replica<'_>, item: Item<'_>) {
    assert!(gate
        .dispatch(roster, item, |_, _| panic!("dispatched after refusal"))
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proof_requires_the_original_live_connection_and_current_membership() {
    let (reader, server, outsider) = tokio::join!(endpoint(), endpoint(), endpoint());
    let key = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&key),
        phone_endpoint: *reader.id().as_bytes(),
    };
    let (mut a, mut b) = (Journal::new(), Journal::new());
    let mut phone = a.alfred_replica(1, "/phone", roots, Site::Phone).unwrap();
    let mut home = b.alfred_replica(1, "/home", roots, Site::Home).unwrap();
    let (out, inbound) = dial(&reader, &server, ALPN).await;
    assert!(Pending::start(inbound.clone(), &mut home).is_err());
    let issued = now_ms();
    let renewal = Renewal {
        issued,
        signatures: vec![phone.attest(issued, &key, issued).unwrap()],
    };
    phone.renew(renewal.clone(), issued).unwrap();
    home.renew(renewal, issued).unwrap();
    let (_other, wrong_peer) = dial(&outsider, &server, ALPN).await;
    assert!(Pending::start(wrong_peer, &mut home).is_err());
    let (_ordinary, wrong_protocol) = dial(&reader, &server, crate::remote::ALPN).await;
    assert!(Pending::start(wrong_protocol, &mut home).is_err());

    let mut answer = |pending: &Pending, channel: &Connection| {
        let response = phone
            .answer_read(
                evidence(channel).unwrap(),
                pending.challenge(),
                &key,
                now_ms(),
            )
            .unwrap();
        serde_json::to_vec(&response).unwrap()
    };
    let (other, other_inbound) = dial(&reader, &server, ALPN).await;
    let pending = Pending::start(inbound.clone(), &mut home).unwrap();
    let wrong = answer(&pending, &other);
    assert!(pending.finish(&mut home, &wrong).is_err());
    let pending = Pending::start(inbound.clone(), &mut home).unwrap();
    let mut extra: serde_json::Value = serde_json::from_slice(&answer(&pending, &out)).unwrap();
    extra["command"] = "read".into();
    assert!(pending
        .finish(&mut home, &serde_json::to_vec(&extra).unwrap())
        .is_err());
    assert!(Pending::start(inbound.clone(), &mut home)
        .unwrap()
        .finish(&mut home, &vec![0; MAX_PROOF_BYTES + 1])
        .is_err());

    let pending = Pending::start(other_inbound.clone(), &mut home).unwrap();
    let proof = answer(&pending, &other);
    let mut closed = pending.finish(&mut home, &proof).unwrap();
    other_inbound.close(1u32.into(), b"");
    denied(&mut closed, &mut home, Item::Chat("after close"));

    let pending = Pending::start(inbound.clone(), &mut home).unwrap();
    let proof = answer(&pending, &out);
    let mut failed = pending.finish(&mut home, &proof).unwrap();
    assert!(failed
        .dispatch(&mut home, Item::Chat("first"), |_, _| Err(
            "send failed".into()
        ))
        .is_err());
    denied(&mut failed, &mut home, Item::Chat("retry"));
    let pending = Pending::start(inbound.clone(), &mut home).unwrap();
    let proof = answer(&pending, &out);
    let mut live = pending.finish(&mut home, &proof).unwrap();
    let pending = Pending::start(inbound, &mut home).unwrap();
    let proof = answer(&pending, &out);
    let removal = phone.removal_request(Target::Phone, &key).unwrap();
    home.observe(removal).unwrap();
    denied(&mut live, &mut home, Item::LiveText("next chunk"));
    assert!(pending.finish(&mut home, &proof).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_off_blocks_the_next_item_of_each_kind_before_any_network_sync() {
    let (reader, server) = tokio::join!(endpoint(), endpoint());
    let (out, inbound) = dial(&reader, &server, ALPN).await;
    let key = new_key().unwrap();
    let service = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: [9; 32],
        phone: signing_identity(&key),
        phone_endpoint: *reader.id().as_bytes(),
    };
    let device = Computer {
        service: signing_identity(&service),
        endpoint: *server.id().as_bytes(),
        link: signing_identity(&new_key().unwrap()),
    };
    let (mut a, mut b) = (Journal::new(), Journal::new());
    let mut phone = a.alfred_replica(1, "/phone", roots, Site::Phone).unwrap();
    let mut pc = b
        .alfred_replica(1, "/computer", roots, Site::Computer(device))
        .unwrap();
    let now = now_ms();
    let (attempt, pins) = pc.begin(now).unwrap();
    let other = phone.pins_for(device).unwrap();
    let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins).unwrap()).unwrap();
    let right = PendingMatch::begin(Side::Phone, attempt.binding(&other).unwrap()).unwrap();
    let commitment = left.commitment();
    let left = left.lock(right.commitment()).unwrap();
    let right = right.lock(commitment).unwrap();
    let reveal = left.reveal();
    let local = left.finish(right.reveal()).unwrap();
    let selection = attempt
        .selection(&other, right.finish(reveal).unwrap(), &local.digits())
        .unwrap();
    let choice = sign(&key, &selection).unwrap();
    let confirmation = attempt.confirmation(&pins, &local, &choice, now).unwrap();
    let join = pc
        .confirm(
            &local,
            &choice,
            &sign(&service, &confirmation).unwrap(),
            now,
        )
        .unwrap();
    pc.apply(phone.accept_join(join, &key, now).unwrap(), now)
        .unwrap();
    let renewal = Renewal {
        issued: now,
        signatures: vec![
            phone.attest(now, &key, now).unwrap(),
            pc.attest(now, &service, now).unwrap(),
        ],
    };
    phone.renew(renewal.clone(), now).unwrap();
    pc.renew(renewal, now).unwrap();
    let mut gates = vec![];
    for item in [
        Item::Chat("message"),
        Item::Memory("memory"),
        Item::LiveText("chunk"),
        Item::RequestAlert { request_id: "r1" },
    ] {
        let pending = Pending::start(inbound.clone(), &mut pc).unwrap();
        let answer = phone
            .answer_read(evidence(&out).unwrap(), pending.challenge(), &key, now_ms())
            .unwrap();
        let mut gate = pending
            .finish(&mut pc, &serde_json::to_vec(&answer).unwrap())
            .unwrap();
        let mut delivered = 0;
        gate.dispatch(&mut pc, item, |connection, _| {
            assert_eq!(connection.stable_id(), inbound.stable_id());
            delivered += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(delivered, 1);
        gates.push((gate, item));
    }
    pc.off().unwrap();
    for (mut gate, item) in gates {
        denied(&mut gate, &mut pc, item);
    }
    assert!(Pending::start(inbound, &mut pc).is_err());
}
