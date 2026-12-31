use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};

fn profile() -> ParticipantConfig {
    serde_json::from_value(json!({
        "id":"example", "display_name":"Example", "effort":"low", "speed":"standard",
        "backend":{
            "kind":"open_ai_compatible", "base_url":"https://api.openai.com/v1",
            "api_key_env":"OPENAI_API_KEY", "model":"text-fixture"
        }
    }))
    .unwrap()
}

#[test]
fn only_the_exact_home_api_binding_can_prepare_a_reply() {
    let profile = profile();
    assert_eq!(key_name(&profile).unwrap(), "OPENAI_API_KEY");
    assert!(prepare(&profile, "System", "Question", "").is_err());
    let original = serde_json::to_value(profile).unwrap();
    for (field, replacement) in [
        ("base_url", json!("http://api.openai.com/v1")),
        ("base_url", json!("https://api.openai.com:8443/v1")),
        ("base_url", json!("https://api.openai.com/v1/other")),
        ("base_url", json!("https://api.openai.com/v1?q")),
        ("model", json!(" ")),
        ("api_key_env", Value::Null),
        ("api_key_env", json!("OTHER")),
    ] {
        let mut value = original.clone();
        value["backend"][field] = replacement;
        assert!(key_name(&serde_json::from_value(value).unwrap()).is_err());
    }
    let mut value = original.clone();
    value["media"] = json!({});
    assert!(key_name(&serde_json::from_value(value).unwrap()).is_err());
    let mut value = original;
    value["backend"] = json!({"kind":"agent","tool":"codex"});
    assert!(key_name(&serde_json::from_value(value).unwrap()).is_err());
}

fn result() -> Value {
    json!({
        "status":"completed",
        "output":[{"type":"message","role":"assistant",
                   "content":[{"type":"output_text","text":"One answer"}]}],
        "usage":{"input_tokens":24,"input_tokens_details":{"cached_tokens":4},
                 "output_tokens":6,"cost":0.000043}
    })
}

#[test]
fn failed_partial_and_tool_responses_preserve_usage_without_publishing_text() {
    let read = |value: &Value| decode(StatusCode::OK, &serde_json::to_vec(value).unwrap()).unwrap();
    let mut value = result();
    value["status"] = json!("incomplete");
    value["incomplete_details"] = json!({"reason":"max_output_tokens"});
    let partial = read(&value);
    assert_eq!(
        partial,
        Reply {
            input_tokens: Some(24),
            output_tokens: Some(6),
            cached_input_tokens: Some(4),
            cost_micros: Some(43),
            ..Default::default()
        }
    );
    let mut value = result();
    value["output"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"function_call","name":"noop","call_id":"call","arguments":"{}"}));
    assert_eq!(read(&value), partial);
    let mut value = result();
    value["output"][0]["status"] = json!("incomplete");
    assert_eq!(read(&value), partial);
    let mut value = result();
    value["error"] = json!({"message":"Never copy provider diagnostics."});
    assert_eq!(read(&value), partial);
    let mut value = result();
    for invalid in [Value::Null, json!(-1), json!(1e30)] {
        value["usage"]["cost"] = invalid;
        assert_eq!(read(&value).cost_micros, None);
    }
    value["cost"] = json!({"usd":0.000012});
    assert_eq!(read(&value).cost_micros, Some(12));
}

// Build only the credential-free loopback request here. All subsequent
// transport, body admission and decoding run through the real adapter.
async fn fixture() -> (TcpListener, Prepared) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let request = client().unwrap().post(format!(
        "http://{}/v1/responses",
        listener.local_addr().unwrap()
    ));
    let bytes = encode(&profile(), "System", "Question").unwrap();
    (listener, Prepared { request, bytes })
}

#[tokio::test]
async fn refusal_at_body_demand_releases_no_prompt() {
    let (listener, prepared) = fixture().await;
    timeout(Duration::from_secs(5), async {
        let sending = prepared
            .send(|handoff| async move { handoff.release_after(|| Err("Withdrawn".into())) });
        let receiving = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut wire = Vec::new();
            // An interrupted request can end with a reset or a clean EOF.
            let _ = socket.read_to_end(&mut wire).await;
            let headers = wire.windows(4).position(|w| w == b"\r\n\r\n");
            assert!(wire.is_empty() || headers == wire.len().checked_sub(4));
        };
        let (outcome, ()) = tokio::join!(sending, receiving);
        assert_eq!(outcome, Err("Withdrawn".into()));
    })
    .await
    .unwrap();
}

#[test]
fn transport_must_still_be_live_before_and_after_reserving() {
    let body = |deadline| {
        let (sender, receiver) = oneshot::channel();
        (
            Handoff {
                sender,
                bytes: vec![1],
                deadline,
            },
            receiver,
        )
    };
    let (expired, _waiting) = body(Instant::now());
    assert!(expired
        .release_after(|| panic!("expired body reserved"))
        .is_err());
    let (closed, peer) = body(Instant::now() + LIMIT);
    drop(peer);
    assert!(closed
        .release_after(|| panic!("closed body reserved"))
        .is_err());
    let (live, peer) = body(Instant::now() + LIMIT);
    let mut consumed = false;
    assert!(live
        .release_after(|| {
            consumed = true;
            drop(peer);
            Ok(())
        })
        .is_err());
    assert!(consumed);
}

#[tokio::test]
async fn one_literal_post_without_retry_or_redirect() {
    for status in [200, 307, 503] {
        let (listener, prepared) = fixture().await;
        timeout(Duration::from_secs(5), async {
            let sending = prepared.send(|handoff| async move { handoff.release() });
            let receiving = async {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut wire = Vec::new();
                let headers = loop {
                    assert!(socket.read_buf(&mut wire).await.unwrap() > 0);
                    if let Some(end) = wire.windows(4).position(|w| w == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let head = String::from_utf8_lossy(&wire[..headers]).to_ascii_lowercase();
                assert!(head.starts_with("post /v1/responses "));
                assert!(!head.contains("authorization"));
                let size: usize = head.lines().find_map(|s| s.strip_prefix("content-length: ")).unwrap().parse().unwrap();
                while wire.len() < headers + size {
                    assert!(socket.read_buf(&mut wire).await.unwrap() > 0);
                }
                let body: Value = serde_json::from_slice(&wire[headers..]).unwrap();
                assert_eq!(body, json!({
                    "model":"text-fixture", "store":false, "stream":false,
                    "service_tier":"default", "reasoning":{"effort":"low"},
                    "input":[
                        {"role":"system","content":[{"type":"input_text","text":"System"}]},
                        {"role":"user","content":[{"type":"input_text","text":"Question"}]}
                    ]
                }));
                let body = if status == 200 { result().to_string() } else { "Unconfirmed".into() };
                let reply = format!("HTTP/1.1 {status} Example\r\nLocation: /elsewhere\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                socket.write_all(reply.as_bytes()).await.unwrap();
            };
            let (outcome, ()) = tokio::join!(sending, receiving);
            if status == 200 {
                let reply = outcome.unwrap();
                assert_eq!(reply.text, "One answer");
                assert_eq!(reply.cost_micros, Some(43));
            } else {
                assert_eq!(outcome, Err(FAILED.into()));
            }
            assert!(timeout(Duration::from_millis(30), listener.accept()).await.is_err());
        }).await.unwrap();
    }
}
