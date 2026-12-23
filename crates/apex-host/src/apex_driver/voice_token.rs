//! Mints short-lived client credentials so the app can stream audio straight to a
//! voice provider without ever holding the long-lived key (spec §3.6, C3 `voice_token`).
//! The two HTTP calls sit behind `TokenTransport`; tests use a fake.
use serde_json::{json, Value};

pub(crate) struct Minted { pub token: String, pub expires_at: u64, pub model: String }

/// Credentials never outlive this many seconds, whatever the provider offers.
const MAX_TTL: u64 = 600;

/// OpenAI Realtime transcription session client secret.
/// Docs: https://platform.openai.com/docs/api-reference/realtime-sessions/create-transcription-session
/// VERIFY-LIVE: endpoint path, `input_audio_transcription.model`, and that the
/// response is `{"client_secret":{"value":…,"expires_at":<unix s>}}`; also whether the
/// secret's lifetime can be requested (we only clamp what comes back).
struct OpenAi;
impl OpenAi {
    const KEY: &'static str = "OPENAI_API_KEY";
    const URL: &'static str = "https://api.openai.com/v1/realtime/transcription_sessions";
    const MODEL: &'static str = "gpt-4o-transcribe";
    fn body() -> Value { json!({"input_audio_transcription": {"model": Self::MODEL}}) }
    fn headers(key: &str) -> Vec<(&'static str, String)> {
        vec![("authorization", format!("Bearer {key}"))]
    }
    fn parse(v: &Value) -> Option<(String, Option<u64>)> {
        let secret = v.get("client_secret")?;
        let token = secret.get("value")?.as_str()?.to_string();
        Some((token, secret.get("expires_at").and_then(Value::as_u64)))
    }
}

/// Gemini Live ephemeral auth token.
/// Docs: https://ai.google.dev/gemini-api/docs/ephemeral-tokens
/// VERIFY-LIVE: v1alpha path `auth_tokens`, request fields `uses`/`expireTime`/
/// `newSessionExpireTime` (RFC 3339), that the `x-goog-api-key` header is accepted,
/// that the response is `{"name":"auth_tokens/…"}` with the whole `name` being the
/// token the client passes as `access_token`, and the Live model's transcription support.
struct Gemini;
impl Gemini {
    const KEY: &'static str = "GEMINI_API_KEY";
    const URL: &'static str = "https://generativelanguage.googleapis.com/v1alpha/auth_tokens";
    const MODEL: &'static str = "gemini-live-2.5-flash-preview";
    fn body(expires_at: u64) -> Value {
        let stamp = rfc3339(expires_at);
        // One session, which must open within the same window.
        json!({"uses": 1, "expireTime": stamp, "newSessionExpireTime": stamp})
    }
    fn headers(key: &str) -> Vec<(&'static str, String)> { vec![("x-goog-api-key", key.to_string())] }
    fn parse(v: &Value) -> Option<String> { Some(v.get("name")?.as_str()?.to_string()) }
}

type Reply<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, &'static str>> + Send + 'a>>;

// Hand-boxed futures: async-trait is only a dev-dependency of apex-host.
pub(crate) trait TokenTransport: Send + Sync {
    /// POST JSON, return the parsed JSON body of a 2xx reply. Error is a short code.
    fn post<'a>(&'a self, url: &'a str, headers: Vec<(&'static str, String)>, body: Value) -> Reply<'a>;
}

struct Reqwest;
impl TokenTransport for Reqwest {
    fn post<'a>(&'a self, url: &'a str, headers: Vec<(&'static str, String)>, body: Value) -> Reply<'a> {
        Box::pin(async move {
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10))
            .build().map_err(|_| "transport")?;
        let mut req = client.post(url).json(&body);
        for (k, v) in headers { req = req.header(k, v); }
        let resp = req.send().await.map_err(|_| "transport")?;
        if !resp.status().is_success() { return Err("provider_error"); }
        resp.json::<Value>().await.map_err(|_| "bad_response")
        })
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub(crate) async fn mint(route: &str) -> Result<Minted, &'static str> {
    mint_with(route, &Reqwest, |name| apex_adapters::keys::lookup(name), now()).await
}

async fn mint_with(
    route: &str, transport: &dyn TokenTransport, key_for: impl Fn(&str) -> Option<String>, now: u64,
) -> Result<Minted, &'static str> {
    let latest = now + MAX_TTL;
    match route {
        "openai" => {
            let key = key_for(OpenAi::KEY).filter(|k| !k.is_empty()).ok_or("no_key")?;
            let v = transport.post(OpenAi::URL, OpenAi::headers(&key), OpenAi::body()).await?;
            let (token, expiry) = OpenAi::parse(&v).filter(|(t, _)| !t.is_empty()).ok_or("bad_response")?;
            // A missing expiry is not trusted: assume the maximum window.
            let expires_at = expiry.unwrap_or(latest).min(latest);
            if expires_at <= now { return Err("bad_response"); }
            Ok(Minted { token, expires_at, model: OpenAi::MODEL.into() })
        }
        "gemini" | "gemini_live" => {
            let key = key_for(Gemini::KEY).filter(|k| !k.is_empty()).ok_or("no_key")?;
            let v = transport.post(Gemini::URL, Gemini::headers(&key), Gemini::body(latest)).await?;
            let token = Gemini::parse(&v).filter(|t| !t.is_empty()).ok_or("bad_response")?;
            Ok(Minted { token, expires_at: latest, model: if route == "gemini_live" { "gemini-live-1" } else { Gemini::MODEL }.into() })
        }
        _ => Err("unknown_route"),
    }
}

/// Unix seconds → `YYYY-MM-DDTHH:MM:SSZ` (civil-from-days, no date crate in the workspace).
fn rfc3339(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake { reply: Result<Value, &'static str>, seen: Mutex<Vec<(String, Vec<(&'static str, String)>, Value)>> }
    impl Fake {
        fn new(reply: Result<Value, &'static str>) -> Self { Self { reply, seen: Mutex::new(vec![]) } }
    }
    impl TokenTransport for Fake {
        fn post<'a>(&'a self, url: &'a str, headers: Vec<(&'static str, String)>, body: Value) -> Reply<'a> {
            self.seen.lock().unwrap().push((url.into(), headers, body));
            let r = self.reply.clone();
            Box::pin(async move { r })
        }
    }
    fn key(_: &str) -> Option<String> { Some("sk-secret".into()) }
    const NOW: u64 = 1_800_000_000;

    #[tokio::test]
    async fn openai_mints_and_clamps_expiry() {
        let f = Fake::new(Ok(json!({"client_secret":{"value":"ek_1","expires_at":NOW + 99_999}})));
        let m = mint_with("openai", &f, key, NOW).await.unwrap();
        assert_eq!((m.token.as_str(), m.expires_at, m.model.as_str()), ("ek_1", NOW + 600, "gpt-4o-transcribe"));
        let seen = f.seen.lock().unwrap();
        assert_eq!(seen[0].0, OpenAi::URL);
        assert_eq!(seen[0].1, vec![("authorization", "Bearer sk-secret".to_string())]);
    }

    #[tokio::test]
    async fn openai_keeps_shorter_expiry_and_defaults_missing() {
        let f = Fake::new(Ok(json!({"client_secret":{"value":"ek","expires_at":NOW + 60}})));
        assert_eq!(mint_with("openai", &f, key, NOW).await.unwrap().expires_at, NOW + 60);
        let f = Fake::new(Ok(json!({"client_secret":{"value":"ek"}})));
        assert_eq!(mint_with("openai", &f, key, NOW).await.unwrap().expires_at, NOW + 600);
        let f = Fake::new(Ok(json!({"client_secret":{"value":"ek","expires_at":NOW - 1}})));
        assert_eq!(mint_with("openai", &f, key, NOW).await.err(), Some("bad_response"));
    }

    #[tokio::test]
    async fn live_mints_only_the_explicit_observer_model() {
        let f = Fake::new(Ok(json!({"name":"auth_tokens/test"})));
        let m = mint_with("gemini_live", &f, key, NOW).await.unwrap();
        assert_eq!(m.model, "gemini-live-1");
        assert_eq!(f.seen.lock().unwrap()[0].2["uses"], 1);
    }

    #[tokio::test]
    async fn gemini_mints_with_single_use_and_ten_minute_expiry() {
        let f = Fake::new(Ok(json!({"name":"auth_tokens/abc"})));
        let m = mint_with("gemini", &f, key, NOW).await.unwrap();
        assert_eq!((m.token.as_str(), m.expires_at), ("auth_tokens/abc", NOW + 600));
        let seen = f.seen.lock().unwrap();
        assert_eq!(seen[0].2["uses"], 1);
        assert_eq!(seen[0].2["expireTime"], rfc3339(NOW + 600));
        assert_eq!(seen[0].1, vec![("x-goog-api-key", "sk-secret".to_string())]);
    }

    #[tokio::test]
    async fn failures_are_short_codes() {
        let f = Fake::new(Ok(json!({})));
        assert_eq!(mint_with("openai", &f, key, NOW).await.err(), Some("bad_response"));
        assert_eq!(mint_with("gemini", &f, key, NOW).await.err(), Some("bad_response"));
        let f = Fake::new(Ok(json!({"client_secret":{"value":""}})));
        assert_eq!(mint_with("openai", &f, key, NOW).await.err(), Some("bad_response"));
        let f = Fake::new(Err("provider_error"));
        assert_eq!(mint_with("openai", &f, key, NOW).await.err(), Some("provider_error"));
    }

    #[tokio::test]
    async fn no_key_or_unknown_route_makes_no_request() {
        let f = Fake::new(Ok(json!({})));
        assert_eq!(mint_with("openai", &f, |_| None, NOW).await.err(), Some("no_key"));
        assert_eq!(mint_with("gemini", &f, |_| Some(String::new()), NOW).await.err(), Some("no_key"));
        assert_eq!(mint_with("deepgram", &f, key, NOW).await.err(), Some("unknown_route"));
        assert!(f.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn rfc3339_known_values() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_709_210_096), "2024-02-29T12:34:56Z");
    }
}
