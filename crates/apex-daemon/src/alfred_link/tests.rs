use super::*;
use apex_provenance::{
    alfred_membership::{
        challenge::{PendingMatch, Side},
        roster::{signing_identity, Applied, Computer, Roots, Site},
    },
    new_key, sign, Journal,
};
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode};
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;

async fn endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![ALPN.to_vec(), crate::remote::ALPN.to_vec()])
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap()
}

async fn dial(client: &Endpoint, server: &Endpoint, alpn: &[u8]) -> (Connection, Connection) {
    let addr = EndpointAddr::new(server.id()).with_ip_addr(server.bound_sockets()[0]);
    let (outbound, inbound) = timeout(WAIT, async {
        tokio::join!(client.connect(addr, alpn), async {
            server.accept().await.unwrap().await
        })
    })
    .await
    .unwrap();
    (outbound.unwrap(), inbound.unwrap())
}

async fn pair(client: &Endpoint, server: &Endpoint, head: Head) -> (Channel, Channel) {
    let (outbound, inbound) = dial(client, server, ALPN).await;
    let mut computer = Channel::connect(outbound, *server.id().as_bytes())
        .await
        .unwrap();
    computer.send(Frame::After(head)).await.unwrap();
    let mut home = Channel::accept(inbound, *client.id().as_bytes())
        .await
        .unwrap();
    assert!(matches!(home.receive().await.unwrap(),Frame::After(h) if h == head));
    (computer, home)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_sync_reconnect_and_off_with_disposable_identities() {
    let (client, server) = tokio::join!(endpoint(), endpoint());
    let phone_key = new_key().unwrap();
    let service = new_key().unwrap();
    let link = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&phone_key),
        phone_endpoint: [2; 32],
    };
    let device = Computer {
        service: signing_identity(&service),
        endpoint: *client.id().as_bytes(),
        link: signing_identity(&link),
    };
    let mut phone_store = Journal::new();
    let mut computer_store = Journal::new();
    let mut home_store = Journal::new();
    let mut phone = phone_store
        .alfred_replica(1, "/phone", roots, Site::Phone)
        .unwrap();
    let mut computer = computer_store
        .alfred_replica(1, "/computer", roots, Site::Computer(device))
        .unwrap();
    let mut home = home_store
        .alfred_replica(1, "/home", roots, Site::Home)
        .unwrap();
    let (attempt, pins) = computer.begin(NOW).unwrap();
    let remote_pins = phone.pins_for(device).unwrap();
    let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins).unwrap()).unwrap();
    let right = PendingMatch::begin(Side::Phone, attempt.binding(&remote_pins).unwrap()).unwrap();
    let prior = right.commitment();
    let right = right.lock(left.commitment()).unwrap();
    let left = left.lock(prior).unwrap();
    let reveal = left.reveal();
    let code = left.finish(right.reveal()).unwrap();
    let selected = attempt
        .selection(&remote_pins, right.finish(reveal).unwrap(), &code.digits())
        .unwrap();
    let selection = sign(&phone_key, &selected).unwrap();
    let confirmation = attempt.confirmation(&pins, &code, &selection, NOW).unwrap();
    let join = computer
        .confirm(
            &code,
            &selection,
            &sign(&service, &confirmation).unwrap(),
            NOW,
        )
        .unwrap();
    let change = phone.accept_join(join, &phone_key, NOW).unwrap();
    home.apply(change, NOW).unwrap();

    let (mut c, mut h) = pair(&client, &server, computer.head()).await;
    let update = home.successor(computer.head()).unwrap().unwrap().clone();
    h.send(Frame::Update(Box::new(update))).await.unwrap();
    let Frame::Update(update) = c.receive().await.unwrap() else {
        panic!()
    };
    assert_eq!(computer.apply(*update, NOW).unwrap(), Applied::Changed);
    assert!(h.challenge(&mut home, NOW).is_err());
    let renewal = Renewal {
        issued: NOW,
        signatures: vec![
            phone.attest(NOW, &phone_key, NOW).unwrap(),
            computer.attest(NOW, &service, NOW).unwrap(),
        ],
    };
    home.renew(renewal.clone(), NOW).unwrap();
    h.send(Frame::Renew(renewal)).await.unwrap();
    let Frame::Renew(renewal) = c.receive().await.unwrap() else {
        panic!()
    };
    computer.renew(renewal, NOW).unwrap();
    let pending = h.challenge(&mut home, NOW).unwrap();
    h.send(Frame::Challenge(Box::new(pending.challenge().clone())))
        .await
        .unwrap();
    let Frame::Challenge(challenge) = c.receive().await.unwrap() else {
        panic!()
    };
    let (response, local) = computer
        .answer_link(c.peer(), c.binding(), &challenge, &service, &link, NOW)
        .unwrap();
    c.send(Frame::Response(response)).await.unwrap();
    let Frame::Response(answer) = h.receive().await.unwrap() else {
        panic!()
    };
    let remote = home.finish_link(pending, answer, NOW).unwrap();
    h.check(&mut home, &remote, NOW).unwrap();
    c.check(&mut computer, &local, NOW).unwrap();
    let (another, other_home) = pair(&client, &server, computer.head()).await;
    assert!(another.check(&mut computer, &local, NOW).is_err());
    assert!(other_home.check(&mut home, &remote, NOW).is_err());

    computer.off().unwrap();
    assert!(c.check(&mut computer, &local, NOW).is_err());
    let target = computer.awaiting_off().unwrap();
    c.send(Frame::Suspend(Box::new(
        computer.removal_request(target, &service).unwrap(),
    )))
    .await
    .unwrap();
    let Frame::Suspend(notice) = h.receive().await.unwrap() else {
        panic!()
    };
    home.observe(*notice).unwrap();
    assert!(h.check(&mut home, &remote, NOW).is_err());
    let removal = phone
        .accept_removal(home.removals()[0].clone(), &phone_key, NOW)
        .unwrap();
    home.apply(removal.clone(), NOW).unwrap();
    h.send(Frame::Update(Box::new(removal))).await.unwrap();
    let Frame::Update(update) = c.receive().await.unwrap() else {
        panic!()
    };
    computer.apply(*update, NOW).unwrap();
    let receipt = computer.receipt(computer.head(), &service).unwrap();
    c.send(Frame::Applied(receipt)).await.unwrap();
    let Frame::Applied(receipt) = h.receive().await.unwrap() else {
        panic!()
    };
    phone.record_receipt(receipt).unwrap();
    assert_eq!(phone.awaiting(phone.head()).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ordinary_pairing_wrong_peers_and_commands_do_not_open_membership() {
    let (client, server) = tokio::join!(endpoint(), endpoint());
    let (outbound, _) = dial(&client, &server, crate::remote::ALPN).await;
    assert!(Channel::connect(outbound, *server.id().as_bytes())
        .await
        .is_err());
    let (outbound, _) = dial(&client, &server, ALPN).await;
    assert!(Channel::connect(outbound, *client.id().as_bytes())
        .await
        .is_err());
    for text in [
        json!({"cmd":"personal_list","args":{}}).to_string(),
        "x".repeat(FRAME_BYTES + 1),
    ] {
        let (outbound, inbound) = dial(&client, &server, ALPN).await;
        let mut c = Channel::connect(outbound, *server.id().as_bytes())
            .await
            .unwrap();
        c.output.send(text).await.unwrap();
        let mut h = Channel::accept(inbound, *client.id().as_bytes())
            .await
            .unwrap();
        assert!(h.receive().await.is_err());
    }
}
