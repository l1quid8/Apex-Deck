use super::*;
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode};

const TEST_WAIT: Duration = Duration::from_secs(5);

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
    let (outbound, inbound) = timeout(TEST_WAIT, async {
        tokio::join!(client.connect(addr, alpn), async {
            server.accept().await.unwrap().await
        })
    })
    .await
    .unwrap();
    (outbound.unwrap(), inbound.unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_channel_pins_both_identities_and_derives_same_binding() {
    let (phone, computer) = tokio::join!(endpoint(), endpoint());
    let (outbound, inbound) = dial(&phone, &computer, ALPN).await;

    let mut phone_channel = Channel::connect(outbound, *computer.id().as_bytes())
        .await
        .unwrap();
    phone_channel.output.send("{}".to_owned()).await.unwrap();
    let computer_channel = Channel::accept(inbound, *phone.id().as_bytes())
        .await
        .unwrap();

    assert_eq!(computer_channel.peer(), *phone.id().as_bytes());
    assert_eq!(phone_channel.peer(), *computer.id().as_bytes());
    assert_eq!(
        computer_channel.binding().unwrap(),
        phone_channel.binding().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_wrong_peer_and_non_enrollment_alpn() {
    let (computer, phone) = tokio::join!(endpoint(), endpoint());

    let (outbound, _) = dial(&computer, &phone, ALPN).await;
    assert!(Channel::connect(outbound, *computer.id().as_bytes())
        .await
        .is_err());

    let (outbound, _) = dial(&computer, &phone, crate::remote::ALPN).await;
    assert!(Channel::connect(outbound, *phone.id().as_bytes())
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_malformed_and_oversized_frames() {
    let (computer, phone) = tokio::join!(endpoint(), endpoint());

    let (outbound, inbound) = dial(&computer, &phone, ALPN).await;
    let mut sender = Channel::connect(outbound, *phone.id().as_bytes())
        .await
        .unwrap();
    sender.output.send("not-json".to_owned()).await.unwrap();
    let mut receiver = Channel::accept(inbound, *computer.id().as_bytes())
        .await
        .unwrap();
    assert!(receiver.receive().await.is_err());

    let (outbound, inbound) = dial(&computer, &phone, ALPN).await;
    let mut sender = Channel::connect(outbound, *phone.id().as_bytes())
        .await
        .unwrap();
    sender
        .output
        .send("x".repeat(FRAME_BYTES + 1))
        .await
        .unwrap();
    let mut receiver = Channel::accept(inbound, *computer.id().as_bytes())
        .await
        .unwrap();
    assert!(receiver.receive().await.is_err());
}
