use super::*;
use apex_provenance::{
    alfred_membership::roster::{
        enrollment::{Action, Enrollment, Frame as CheckFrame, Installation, Prompt, Store},
        signing_identity, Applied, Computer, Roots, Site,
    },
    new_key, Journal,
};
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode};
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;

async fn endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![
            ALPN.to_vec(),
            enrollment::ALPN.to_vec(),
            crate::remote::ALPN.to_vec(),
        ])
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
    let (client, server, mobile) = tokio::join!(endpoint(), endpoint(), endpoint());
    let phone_key = new_key().unwrap();
    let service = new_key().unwrap();
    let link = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&phone_key),
        phone_endpoint: *mobile.id().as_bytes(),
    };
    let device = Computer {
        service: signing_identity(&service),
        endpoint: *client.id().as_bytes(),
        link: signing_identity(&link),
    };
    // Use separate, restartable snapshots. A number comparison now has to
    // cross an actual direct phone connection before the home can see a join.
    let mut phone_disk = Vec::new();
    let mut pc_disk = Vec::new();
    let mut phone_storage = Store::new(Journal::new(), |j| {
        phone_disk = serde_json::to_vec(j).unwrap();
        Ok(())
    })
    .unwrap();
    let mut pc_storage = Store::new(Journal::new(), |j| {
        pc_disk = serde_json::to_vec(j).unwrap();
        Ok(())
    })
    .unwrap();
    let (outbound, inbound) = dial(&mobile, &client, enrollment::ALPN).await;
    let mut p = enrollment::Channel::connect(outbound, device.endpoint)
        .await
        .unwrap();
    let mut mobile_check = Enrollment::connect(
        Installation {
            uid: 1,
            folder: "/phone",
            roots,
            site: Site::Phone,
            signer: &phone_key,
        },
        device,
        p.peer(),
        p.binding().unwrap(),
    )
    .unwrap();
    p.send(mobile_check.start(&mut phone_storage, NOW).unwrap())
        .await
        .unwrap();
    let mut d = enrollment::Channel::accept(inbound, roots.phone_endpoint)
        .await
        .unwrap();
    let mut pc_check = Enrollment::connect(
        Installation {
            uid: 1,
            folder: "/computer",
            roots,
            site: Site::Computer(device),
            signer: &service,
        },
        device,
        d.peer(),
        d.binding().unwrap(),
    )
    .unwrap();

    // Exchange commitments and reveals before either native decision.
    for _ in 0..2 {
        let reply = pc_check
            .receive(&mut pc_storage, d.receive().await.unwrap(), NOW)
            .unwrap()
            .unwrap();
        d.send(reply).await.unwrap();
        let reply = mobile_check
            .receive(&mut phone_storage, p.receive().await.unwrap(), NOW)
            .unwrap()
            .unwrap();
        p.send(reply).await.unwrap();
    }
    assert!(pc_check
        .receive(&mut pc_storage, d.receive().await.unwrap(), NOW)
        .unwrap()
        .is_none());
    let Some(Prompt::ShowNumber { code, attempt_id }) =
        pc_check.prompt(&mut pc_storage, NOW).unwrap()
    else {
        panic!()
    };
    let Some(Prompt::Choose {
        challenges,
        attempt_id: other,
    }) = mobile_check.prompt(&mut phone_storage, NOW).unwrap()
    else {
        panic!()
    };
    assert_eq!(attempt_id, other);
    assert!(challenges.contains(&code));
    let selection = mobile_check
        .decide(
            &mut phone_storage,
            attempt_id,
            Action::Choose(code.clone()),
            NOW,
        )
        .unwrap();
    p.send(selection).await.unwrap();
    assert!(pc_check
        .receive(&mut pc_storage, d.receive().await.unwrap(), NOW)
        .unwrap()
        .is_none());
    assert_eq!(
        pc_check.prompt(&mut pc_storage, NOW).unwrap(),
        Some(Prompt::Confirm { attempt_id, code })
    );
    d.send(
        pc_check
            .decide(&mut pc_storage, attempt_id, Action::Yes, NOW)
            .unwrap(),
    )
    .await
    .unwrap();
    let Some(CheckFrame::Update(change)) = mobile_check
        .receive(&mut phone_storage, p.receive().await.unwrap(), NOW)
        .unwrap()
    else {
        panic!()
    };

    // Lose the direct reply after both stores saved. Catch up via the home.
    drop((p, d, phone_storage, pc_storage));
    let mut phone_store = Journal::open(&phone_disk, &roots.phone).unwrap();
    let mut computer_store = Journal::open(&pc_disk, &device.service).unwrap();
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
    home.apply(*change, NOW).unwrap();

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
