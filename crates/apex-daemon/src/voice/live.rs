use serde::{Deserialize, Serialize};

const OPENAI_KEY_NAME: &str = "OPENAI_API_KEY";
// GPT-Live-1.2 WebRTC SDP exchange endpoint (distinct from audio-only Realtime API in realtime.rs).
// Requires an OpenAI Platform API key (OPENAI_API_KEY); ChatGPT/Codex subscriptions are rejected.
const LIVE_SESSIONS_ENDPOINT: &str = "https://api.openai.com/v1/live/sessions";

pub const DEFAULT_MODEL: &str = "gpt-live-1.2";
pub const DEFAULT_VOICE: &str = "verse";
pub const CLIENT_DELEGATION_TYPE: &str = "client";

const ALLOWED_VOICES: &[&str] = &[
    "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse", "marin", "cedar",
];

pub const SUBSCRIPTION_REJECTED_HINT: &str =
    "GPT-Live-1.2 requires an OpenAI Platform API key (OPENAI_API_KEY from platform.openai.com). ChatGPT and Codex subscriptions are rejected by OpenAI's Live API.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSessionResult {
    pub sdp: String,
    pub model: String,
    pub voice: String,
    pub session_id: Option<String>,
    pub delegation: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LiveSessionArgs {
    pub sdp: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub tools: Option<Vec<serde_json::Value>>,
}

pub fn normalize_model(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(DEFAULT_MODEL)
        .to_string()
}

pub fn normalize_voice(raw: Option<&str>) -> String {
    let lower = raw
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_VOICE)
        .to_ascii_lowercase();
    if ALLOWED_VOICES.contains(&lower.as_str()) {
        lower
    } else {
        DEFAULT_VOICE.to_string()
    }
}

pub fn build_session_payload(args: &LiveSessionArgs) -> (String, String, serde_json::Value) {
    let model = normalize_model(args.model.as_deref());
    let voice = normalize_voice(args.voice.as_deref());

    // Always force client delegation so desktop actions never auto-execute
    // outside ApexDriver Host verification.
    let mut session = serde_json::json!({
        "model": model,
        "audio": {
            "output": {
                "voice": voice,
            }
        },
        "delegation": { "type": CLIENT_DELEGATION_TYPE },
    });

    if let Some(inst) = args.instructions.as_deref() {
        if !inst.trim().is_empty() {
            session["instructions"] = serde_json::Value::String(inst.to_string());
        }
    }
    if let Some(tools) = args.tools.as_ref() {
        if !tools.is_empty() {
            session["tools"] = serde_json::Value::Array(tools.clone());
        }
    }

    let payload = serde_json::json!({
        "session": session,
        "transport": {
            "type": "webrtc",
            "sdp": args.sdp,
        },
    });

    (model, voice, payload)
}

/// Performs the `POST /v1/live/sessions` WebRTC SDP exchange with OpenAI's Live API.
/// Never logs or echoes API keys or upstream error bodies.
pub async fn create_session(
    api_key: &str,
    args: LiveSessionArgs,
    base_url: Option<&str>,
) -> Result<LiveSessionResult, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(format!("Missing OpenAI API key. {SUBSCRIPTION_REJECTED_HINT}"));
    }
    if args.sdp.trim().is_empty() {
        return Err("Missing WebRTC SDP offer for GPT-Live-1.2 session.".into());
    }

    let (model, voice, body) = build_session_payload(&args);
    let url = base_url.unwrap_or(LIVE_SESSIONS_ENDPOINT);

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| format!("GPT-Live client error: {e}"))?;

    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Network error talking to OpenAI Live API: {e}"))?;

    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = resp
        .text()
        .await
        .map_err(|_| "Read error from OpenAI Live API".to_string())?;

    if !status.is_success() {
        // Never echo response body – it could contain key material or secrets.
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(format!(
                "OpenAI API key rejected ({status}). {SUBSCRIPTION_REJECTED_HINT}"
            ));
        }
        return Err(format!("OpenAI Live API error {status}"));
    }

    if content_type.contains("application/sdp") || text.trim_start().starts_with("v=") {
        return Ok(LiveSessionResult {
            sdp: text,
            model,
            voice,
            session_id: None,
            delegation: serde_json::json!({ "type": CLIENT_DELEGATION_TYPE }),
        });
    }

    let v: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| "Could not parse OpenAI Live API response".to_string())?;

    if let Some(t) = v.pointer("/transport/type").and_then(|x| x.as_str()) {
        if t != "webrtc" {
            return Err(format!("Unexpected OpenAI Live API transport type: {t}"));
        }
    }

    let sdp = v
        .pointer("/transport/sdp")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "OpenAI Live API response did not contain transport.sdp".to_string())?
        .to_string();

    let session_id = v
        .pointer("/session/id")
        .and_then(|x| x.as_str())
        .map(str::to_string);

    let parsed_model = v
        .pointer("/session/model")
        .and_then(|x| x.as_str())
        .unwrap_or(&model)
        .to_string();

    let parsed_voice = v
        .pointer("/session/audio/output/voice")
        .and_then(|x| x.as_str())
        .unwrap_or(&voice)
        .to_string();

    let delegation = v
        .pointer("/session/delegation")
        .filter(|d| d.is_object())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({ "type": CLIENT_DELEGATION_TYPE }));

    Ok(LiveSessionResult {
        sdp,
        model: parsed_model,
        voice: parsed_voice,
        session_id,
        delegation,
    })
}

pub fn lookup_key() -> Option<String> {
    apex_adapters::keys::lookup(OPENAI_KEY_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn fake_live_server(
        expected_key: &'static str,
        content_type: &'static str,
        response_body: String,
        status: u16,
    ) -> (SocketAddr, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 32768];
            let n = tokio::time::timeout(std::time::Duration::from_secs(2), socket.read(&mut buf))
                .await
                .unwrap_or(Ok(0))
                .unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            if !req.contains(expected_key) {
                let body = "invalid api key";
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                return req;
            }
            let status_text = match status {
                200 => "OK",
                201 => "Created",
                _ => "Error",
            };
            let resp = format!(
                "HTTP/1.1 {status} {status_text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            req
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn exchanges_sdp_with_published_openai_live_session_shape() {
        // Independent fixture matching OpenAI's documented POST /v1/live/sessions 201 Created response:
        // https://developers.openai.com/api/reference/resources/live/methods/create/
        let published_response = r#"{
            "session": {
                "id": "live_123"
            },
            "transport": {
                "type": "webrtc",
                "sdp": "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n"
            }
        }"#
        .to_string();
        let (addr, handle) =
            fake_live_server("sk-live-test", "application/json", published_response, 201).await;

        let url = format!("http://{addr}/v1/live/sessions");
        let res = create_session(
            "sk-live-test",
            LiveSessionArgs {
                sdp: "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\n".into(),
                model: None,
                voice: Some("Marin".into()),
                instructions: Some("Assist carefully.".into()),
                tools: None,
            },
            Some(&url),
        )
        .await
        .expect("live session ok");

        let req = handle.await.unwrap();
        assert!(req.contains("POST /v1/live/sessions"));
        let (_, body_str) = req.split_once("\r\n\r\n").expect("http request body");
        let sent: serde_json::Value = serde_json::from_str(body_str).expect("valid json body");
        assert!(sent.get("model").is_none(), "must not send flat model");
        assert!(sent.get("sdp").is_none(), "must not send flat sdp");
        assert!(sent.get("voice").is_none(), "must not send flat voice");
        assert_eq!(sent.pointer("/session/model").and_then(|x| x.as_str()), Some("gpt-live-1.2"));
        assert_eq!(
            sent.pointer("/session/audio/output/voice").and_then(|x| x.as_str()),
            Some("marin")
        );
        assert_eq!(
            sent.pointer("/session/delegation/type").and_then(|x| x.as_str()),
            Some("client")
        );
        assert_eq!(
            sent.pointer("/session/instructions").and_then(|x| x.as_str()),
            Some("Assist carefully.")
        );
        assert_eq!(sent.pointer("/transport/type").and_then(|x| x.as_str()), Some("webrtc"));
        assert_eq!(
            sent.pointer("/transport/sdp").and_then(|x| x.as_str()),
            Some("v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\n")
        );

        assert_eq!(res.model, "gpt-live-1.2");
        assert_eq!(res.voice, "marin");
        assert_eq!(res.session_id.as_deref(), Some("live_123"));
        assert_eq!(res.delegation, serde_json::json!({ "type": "client" }));
        assert!(res.sdp.starts_with("v=0"));
    }

    #[tokio::test]
    async fn rejects_flat_response_missing_transport_sdp() {
        let flat_body = serde_json::json!({
            "id": "live_flat",
            "model": "gpt-live-1.2",
            "sdp": "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n"
        })
        .to_string();
        let (addr, handle) =
            fake_live_server("sk-live-test", "application/json", flat_body, 201).await;

        let url = format!("http://{addr}/v1/live/sessions");
        let err = create_session(
            "sk-live-test",
            LiveSessionArgs {
                sdp: "v=0\r\n".into(),
                model: None,
                voice: None,
                instructions: None,
                tools: None,
            },
            Some(&url),
        )
        .await
        .unwrap_err();
        assert!(err.contains("transport.sdp"));
        handle.abort();
    }

    #[tokio::test]
    async fn supports_raw_application_sdp_answer() {
        let answer = "v=0\r\no=- 9 9 IN IP4 127.0.0.1\r\n".to_string();
        let (addr, handle) =
            fake_live_server("sk-live-sdp", "application/sdp", answer.clone(), 200).await;

        let url = format!("http://{addr}/v1/live/sessions");
        let res = create_session(
            "sk-live-sdp",
            LiveSessionArgs {
                sdp: "v=0\r\n".into(),
                model: Some("gpt-live-1.2".into()),
                voice: None,
                instructions: None,
                tools: None,
            },
            Some(&url),
        )
        .await
        .expect("raw sdp ok");

        assert_eq!(res.sdp, answer);
        assert_eq!(res.model, "gpt-live-1.2");
        assert_eq!(res.voice, DEFAULT_VOICE);
        assert_eq!(res.delegation, serde_json::json!({ "type": "client" }));
        handle.abort();
    }

    #[tokio::test]
    async fn rejects_missing_key_and_empty_sdp_without_network() {
        let key_err = create_session(
            "   ",
            LiveSessionArgs {
                sdp: "v=0\r\n".into(),
                model: None,
                voice: None,
                instructions: None,
                tools: None,
            },
            Some("http://127.0.0.1:1"),
        )
        .await
        .unwrap_err();
        assert!(key_err.contains("OPENAI_API_KEY"));
        assert!(key_err.contains("ChatGPT"));

        let sdp_err = create_session(
            "sk-present",
            LiveSessionArgs {
                sdp: "   ".into(),
                model: None,
                voice: None,
                instructions: None,
                tools: None,
            },
            Some("http://127.0.0.1:1"),
        )
        .await
        .unwrap_err();
        assert!(sdp_err.contains("SDP"));
        assert!(!sdp_err.contains("sk-present"));
    }

    #[tokio::test]
    async fn surfaces_401_with_subscription_rejection_hint_and_no_secret_leak() {
        let (addr, handle) = fake_live_server(
            "expected-key",
            "application/json",
            r#"{"error":"sk-secret-body"}"#.into(),
            401,
        )
        .await;
        let url = format!("http://{addr}/v1/live/sessions");
        let err = create_session(
            "wrong-key",
            LiveSessionArgs {
                sdp: "v=0\r\n".into(),
                model: None,
                voice: None,
                instructions: None,
                tools: None,
            },
            Some(&url),
        )
        .await
        .unwrap_err();
        assert!(err.contains("rejected"));
        assert!(err.contains("ChatGPT"));
        assert!(err.contains("Codex"));
        assert!(!err.contains("sk-secret-body"));
        assert!(!err.contains("wrong-key"));
        handle.abort();
    }
}
