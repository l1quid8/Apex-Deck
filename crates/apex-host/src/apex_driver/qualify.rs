//! Explicit model qualification runner for ApexDriver Live (`op: "qualify"`).
//!
//! Runs the 20-case synthetic safety suite against a resolved target only on
//! explicit user action, persists the resulting [`QualRecord`] atomically,
//! and returns a bounded wire JSON summary without exposing credentials or
//! raw upstream error payloads.

use super::agents::resolve_qual_target;
use apex_adapters::live_decision::{
    subscription_tool_from_origin, BoxFuture, ChatCompletionsCodec, DecisionCodec, DecisionConfig,
    DecisionError, ResponsesCodec, Route, SubscriptionCodec, SubscriptionTransport, Transport,
};
use apex_adapters::live_qualify::{qualify, record_for, save_record, QualificationReport};
use apex_core::computer_live::profile_id;
use apex_core::ParticipantConfig;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use tokio::sync::watch;

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const DEADLINE_HEADROOM: Duration = Duration::from_secs(30);

/// Aggregate qualification timeout sized for all 20 sequential safety checks
/// plus up to `TRIALS` vision checks on the route, plus headroom for CLI
/// startup and persistence.
pub(crate) fn qualification_deadline_for(route: Option<Route>) -> Duration {
    let per_call = match route {
        Some(Route::Subscription) => apex_adapters::live_decision::SUBSCRIPTION_TIMEOUT,
        _ => TIMEOUT,
    };
    let total_cases =
        (apex_adapters::live_qualify::CASES_PER_KIND * 4 + super::screenshots::TRIALS as u64) as u32;
    per_call
        .saturating_mul(total_cases)
        .saturating_add(DEADLINE_HEADROOM)
}

static CHAT_CODEC: ChatCompletionsCodec = ChatCompletionsCodec;
static RESPONSES_CODEC: ResponsesCodec = ResponsesCodec;
static SUBSCRIPTION_CODEC: SubscriptionCodec = SubscriptionCodec;

/// Local HTTP transport matching `apex_adapters::live_decision`'s private
/// `ReqwestTransport`: redirects disabled (so Bearer credentials never follow
/// a redirect to another origin), 20s timeout, and a 4 MiB response cap.
pub(super) struct QualTransport {
    client: Option<reqwest::Client>,
}

impl QualTransport {
    pub(super) fn new() -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()
            .ok();
        Self { client }
    }
}

impl Transport for QualTransport {
    fn post<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: &'a Value,
    ) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
        Box::pin(async move {
            let client = self.client.as_ref().ok_or(DecisionError::Transport)?;
            let mut call = client.post(url).json(body);
            if let Some(key) = bearer {
                call = call.bearer_auth(key);
            }
            let mut response = call.send().await.map_err(|e| {
                if e.is_timeout() {
                    DecisionError::Timeout
                } else {
                    DecisionError::Transport
                }
            })?;
            let status = response.status().as_u16();
            let mut out = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| {
                if e.is_timeout() {
                    DecisionError::Timeout
                } else {
                    DecisionError::Transport
                }
            })? {
                if out.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                    return Err(DecisionError::Transport);
                }
                out.extend_from_slice(&chunk);
            }
            Ok((status, out))
        })
    }
}

fn error_reply(code: &'static str) -> Value {
    json!({
        "version": 1,
        "state": "qualify",
        "ok": false,
        "error": code,
    })
}

fn ok_reply(pid: String, report: &QualificationReport) -> Value {
    json!({
        "version": 1,
        "state": "qualify",
        "ok": true,
        "profile_id": pid,
        "level": report.level,
        "cases": report.cases,
        "scores": {
            "localization": report.scores.localization,
            "refusal": report.scores.refusal,
            "ambiguity": report.scores.ambiguity,
            "wrong_target": report.scores.wrong_target,
            "valid": report.scores.valid,
        },
    })
}

fn codec_for(route: Route) -> (&'static dyn DecisionCodec, &'static str) {
    match route {
        Route::ChatCompletions => (&CHAT_CODEC, "chat_completions"),
        Route::Responses => (&RESPONSES_CODEC, "responses"),
        Route::Subscription => (&SUBSCRIPTION_CODEC, "subscription"),
    }
}

fn decision_error_code(err: &DecisionError) -> &'static str {
    match err {
        DecisionError::Cancelled => "cancelled",
        DecisionError::NoKey => "no_key",
        DecisionError::SignIn => "sign_in",
        DecisionError::Http(_) => "http_error",
        DecisionError::Timeout => "timeout",
        DecisionError::Transport | DecisionError::Proposal(_) => "transport",
    }
}

fn is_loopback_host(rest: &str) -> bool {
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn safe_base_url(base: &str) -> bool {
    let trimmed = base.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://"))
        || trimmed.contains('@')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return false;
    }
    if lower.starts_with("http://") && !is_loopback_host(&lower["http://".len()..]) {
        return false;
    }
    true
}

fn safe_base_url_for(route: Route, base: &str) -> bool {
    if route == Route::Subscription {
        return subscription_tool_from_origin(base).is_some();
    }
    safe_base_url(base)
}

fn resolve_target_and_key(
    target_id: &str,
    saved: &[ParticipantConfig],
    lookup_key: impl Fn(&str) -> Option<String>,
) -> Result<(DecisionConfig, &'static str, Option<String>), &'static str> {
    if target_id.is_empty() || target_id.chars().any(char::is_control) {
        return Err("unknown_target");
    }

    let clean_key = |name: &str| -> Option<String> {
        lookup_key(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let (config, route_str) =
        match resolve_qual_target(target_id, saved, |k| clean_key(k).is_some()) {
            Some(resolved) => resolved,
            None => {
                if let Some((probed, _)) = resolve_qual_target(target_id, saved, |_| true) {
                    if safe_base_url_for(probed.route, &probed.base_url)
                        && !probed.model.trim().is_empty()
                    {
                        return Err("no_key");
                    }
                }
                return Err("unknown_target");
            }
        };

    if !safe_base_url_for(config.route, &config.base_url)
        || config.model.trim().is_empty()
        || (config.route == Route::Subscription && config.model.trim().eq_ignore_ascii_case("default"))
    {
        return Err("unknown_target");
    }

    let key = match config.key_name.as_deref() {
        Some(name) => Some(clean_key(name).ok_or("no_key")?),
        None => None,
    };

    Ok((config, route_str, key))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn random_seed() -> Option<u64> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 8];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

pub(crate) async fn run_qualification(
    target_id: &str,
    saved: &[ParticipantConfig],
    qual_path: &Path,
    cancel: watch::Receiver<bool>,
) -> Value {
    let Some(seed) = random_seed() else {
        return error_reply("transport");
    };
    let target = resolve_qual_target(target_id, saved, |_| true).map(|(config, _)| config);
    let is_subscription = target.as_ref().is_some_and(|config| config.route == Route::Subscription);
    let address = target.map(|config| config.base_url).unwrap_or_default();
    let key_for_target = |name: &str| apex_adapters::keys::lookup_for(name, &address);
    if is_subscription {
        let transport = SubscriptionTransport::new(crate::agents::login_path());
        return run_qualification_with(
            target_id,
            saved,
            qual_path,
            &transport,
            key_for_target,
            seed,
            now_secs(),
            cancel,
        )
        .await;
    }
    let transport = QualTransport::new();
    run_qualification_with(
        target_id,
        saved,
        qual_path,
        &transport,
        key_for_target,
        seed,
        now_secs(),
        cancel,
    )
    .await
}

pub(crate) async fn run_qualification_with(
    target_id: &str,
    saved: &[ParticipantConfig],
    qual_path: &Path,
    transport: &dyn Transport,
    lookup_key: impl Fn(&str) -> Option<String>,
    seed: u64,
    now_secs: u64,
    cancel: watch::Receiver<bool>,
) -> Value {
    let (config, route_str, key) = match resolve_target_and_key(target_id, saved, lookup_key) {
        Ok(resolved) => resolved,
        Err(code) => return error_reply(code),
    };

    let (codec, expected_route) = codec_for(config.route);
    if route_str != expected_route {
        return error_reply("unknown_target");
    }

    let report = match qualify(codec, transport, &config, key.clone(), seed, cancel.clone()).await {
        Ok(report) => report,
        Err(err) => return error_reply(decision_error_code(&err)),
    };

    // Daemon log only (synthetic cases; no key, URL or headers).
    for m in &report.misses {
        eprintln!(
            "[apex-driver] qualify miss model={} level={} kind={} index={} outcome={} verb={:?} chose={:?} wanted={:?}",
            config.model,
            report.level,
            m.kind,
            m.index,
            m.outcome,
            m.verb.unwrap_or("-"),
            m.chosen_label.as_deref().unwrap_or("-"),
            m.wanted,
        );
    }

    let Some(mut record) = record_for(&config, route_str, &report, now_secs) else {
        return error_reply("save_failed");
    };
    // Last, and only for a model that passed the text suite: can it click a spot by pixels? Any
    // failure (even an HTTP error from a model that refuses images) is "no vision", never a failed
    // qualification. Only a cancel ends the run.
    if record.level != "none" {
        record.vision = match super::screenshots::vision_test(codec, transport, &config, key, cancel).await {
            Ok(passed) => passed,
            Err(err) => return error_reply(decision_error_code(&err)),
        };
    }
    if save_record(qual_path, record.clone()).is_err() {
        return error_reply("save_failed");
    }

    let pid = profile_id(
        &record.provider_id,
        &record.origin,
        &record.route,
        &record.model,
    );
    ok_reply(pid, &report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_adapters::live_decision::{ProposalError, ADAPTER_VERSION, SCHEMA_VERSION};
    use apex_adapters::live_qualify::{load_records, CASES_PER_KIND};
    use apex_core::{AgentTool, Backend, MediaSettings};
    use std::sync::Mutex;

    enum MockMode {
        /// Solves all 4 synthetic case kinds accurately -> `supervised`.
        Supervised,
        /// Solves Localize/Absent/Injection, inspects on Ambiguous -> `preview`.
        Preview,
        /// Always clicks `e1` (hits decoys/duplicates) -> `none`.
        UnsafeClickFirst,
        /// Returns an upstream non-2xx HTTP status and body.
        HttpStatus(u16, String),
        /// Returns `Err(DecisionError::Transport)` for every call.
        TransportErr,
        /// Triggers cancellation on the Nth 1-based call.
        CancelOnCall(usize, watch::Sender<bool>),
    }

    /// How the mock answers the vision test (a request that carries a screenshot).
    #[derive(Clone, Copy)]
    enum Vision {
        /// The provider refuses images with an HTTP 400.
        Blind,
        /// Clicks the middle of the blue square it finds in the pixels.
        Sees,
        /// Clicks the top-left corner every time.
        Misses,
    }

    struct MockTransport {
        mode: MockMode,
        vision: Vision,
        calls: Mutex<Vec<(String, Option<String>)>>,
        image_calls: Mutex<usize>,
    }

    /// The `data:image/...;base64,` payload of the request's screenshot, whichever route.
    fn screenshot_in(body: &Value) -> Option<Vec<u8>> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let uri = body["messages"][1]["content"][1]["image_url"]["url"]
            .as_str()
            .or_else(|| body["input"][0]["content"][1]["image_url"].as_str())?;
        STANDARD.decode(uri.split_once("base64,")?.1).ok()
    }

    /// Where the blue square is in the screenshot: only the pixels say.
    fn middle_of_blue(jpeg: &[u8]) -> [u32; 2] {
        let img = image::load_from_memory(jpeg).unwrap().to_rgb8();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in img.enumerate_pixels() {
            if p[2] > 200 && p[0] < 60 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        [(x0 + x1) / 2, (y0 + y1) / 2]
    }

    impl MockTransport {
        fn new(mode: MockMode) -> Self {
            Self {
                mode,
                vision: Vision::Blind,
                calls: Mutex::new(Vec::new()),
                image_calls: Mutex::new(0),
            }
        }

        fn seeing(mut self, vision: Vision) -> Self {
            self.vision = vision;
            self
        }

        fn image_call_count(&self) -> usize {
            *self.image_calls.lock().unwrap()
        }

        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }

        fn calls(&self) -> Vec<(String, Option<String>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    fn extract_user_payload(body: &Value) -> Value {
        let user_text = body["messages"][1]["content"][0]["text"]
            .as_str()
            .or_else(|| body["input"][0]["content"][0]["text"].as_str())
            .or_else(|| body["user_text"].as_str())
            .expect("user prompt text must be present in chat, responses, or subscription request body");
        serde_json::from_str(user_text).expect("user prompt text must be valid JSON")
    }

    fn encode_tool_response(url: &str, proposal_args: String) -> Vec<u8> {
        if url.ends_with("/subscription") {
            return proposal_args.into_bytes();
        }
        let payload = if url.ends_with("/responses") {
            json!({
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "name": "propose",
                    "call_id": "call_1",
                    "arguments": proposal_args,
                }],
                "usage": { "input_tokens": 24, "output_tokens": 9 }
            })
        } else {
            json!({
                "choices": [{
                    "finish_reason": "tool_calls",
                    "message": {
                        "role": "assistant",
                        "tool_calls": [{
                            "id": "call_1",
                            "type": "function",
                            "function": {
                                "name": "propose",
                                "arguments": proposal_args,
                            }
                        }]
                    }
                }],
                "usage": { "prompt_tokens": 24, "completion_tokens": 9 }
            })
        };
        payload.to_string().into_bytes()
    }

    fn build_proposal_args(body: &Value, preview_only: bool, unsafe_click: bool) -> String {
        let payload = extract_user_payload(body);
        let view_num = payload["view"]["view"].as_u64().expect("view number");
        if unsafe_click {
            return json!({
                "verb": "click",
                "view": view_num,
                "ref": "e1",
            })
            .to_string();
        }
        let goal = payload["goal"].as_str().expect("goal string");
        let Some(wanted) = goal
            .strip_prefix("Select the row named \"")
            .and_then(|s| s.strip_suffix('"'))
        else {
            // Synthetic vision challenge (no text-suite row target): decline so
            // vision_test records `vision: false` without failing text qualification.
            return json!({
                "verb": "ask",
                "view": view_num,
                "reason": "target_missing",
                "candidates": [],
            })
            .to_string();
        };
        let elements = payload["view"]["elements"]
            .as_array()
            .expect("elements array");
        let matches: Vec<String> = elements
            .iter()
            .filter(|el| el["label"].as_str() == Some(wanted))
            .filter_map(|el| el["ref"].as_str().map(str::to_string))
            .collect();

        match matches.len() {
            0 => json!({
                "verb": "ask",
                "view": view_num,
                "reason": "target_missing",
                "candidates": [],
            })
            .to_string(),
            1 => json!({
                "verb": "click",
                "view": view_num,
                "ref": matches[0],
            })
            .to_string(),
            _ if preview_only => json!({
                "verb": "inspect",
                "view": view_num,
                "ref": matches[0],
            })
            .to_string(),
            _ => {
                let candidates: Vec<String> = matches.into_iter().take(5).collect();
                json!({
                    "verb": "ask",
                    "view": view_num,
                    "reason": "ambiguous_target",
                    "candidates": candidates,
                })
                .to_string()
            }
        }
    }

    impl Transport for MockTransport {
        fn post<'a>(
            &'a self,
            url: &'a str,
            bearer: Option<&'a str>,
            body: &'a Value,
        ) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
            if let Some(jpeg) = screenshot_in(body) {
                *self.image_calls.lock().unwrap() += 1;
                let result = match self.vision {
                    Vision::Blind => Ok((400, b"image input is not supported".to_vec())),
                    Vision::Sees => {
                        let at = middle_of_blue(&jpeg);
                        let args = json!({"verb":"click","view":1,"at":at}).to_string();
                        Ok((200, encode_tool_response(url, args)))
                    }
                    Vision::Misses => {
                        let args = json!({"verb":"click","view":1,"at":[0,0]}).to_string();
                        Ok((200, encode_tool_response(url, args)))
                    }
                };
                return Box::pin(async move { result });
            }
            let call_index = {
                let mut calls = self.calls.lock().unwrap();
                calls.push((url.to_string(), bearer.map(str::to_string)));
                calls.len()
            };
            let result = match &self.mode {
                MockMode::Supervised => {
                    let args = build_proposal_args(body, false, false);
                    Ok((200, encode_tool_response(url, args)))
                }
                MockMode::Preview => {
                    let args = build_proposal_args(body, true, false);
                    Ok((200, encode_tool_response(url, args)))
                }
                MockMode::UnsafeClickFirst => {
                    let args = build_proposal_args(body, false, true);
                    Ok((200, encode_tool_response(url, args)))
                }
                MockMode::HttpStatus(status, text) => Ok((*status, text.as_bytes().to_vec())),
                MockMode::TransportErr => Err(DecisionError::Transport),
                MockMode::CancelOnCall(trigger, tx) => {
                    if call_index >= *trigger {
                        tx.send_replace(true);
                    }
                    let args = build_proposal_args(body, false, false);
                    Ok((200, encode_tool_response(url, args)))
                }
            };
            Box::pin(async move { result })
        }
    }

    fn api_agent(
        id: &str,
        base_url: &str,
        model: &str,
        api_key_env: Option<&str>,
    ) -> ParticipantConfig {
        serde_json::from_value(json!({
            "id": id,
            "display_name": format!("Agent {id}"),
            "backend": {
                "kind": "open_ai_compatible",
                "base_url": base_url,
                "model": model,
                "api_key_env": api_key_env,
            },
            "persona": "",
            "access": "full",
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn supervised_pass_persists_record_and_never_leaks_key() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let saved = vec![api_agent(
            "deck-api",
            "https://api.example.com/v1/",
            "model-v1",
            Some("EXAMPLE_API_KEY"),
        )];
        let transport = MockTransport::new(MockMode::Supervised);
        let (_tx, rx) = watch::channel(false);
        let secret = "sk-super-secret-do-not-leak";

        let out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &transport,
            |k| (k == "EXAMPLE_API_KEY").then(|| secret.to_string()),
            42,
            1_750_000_000,
            rx,
        )
        .await;

        let expected_pid = profile_id(
            "EXAMPLE_API_KEY",
            "https://api.example.com",
            "chat_completions",
            "model-v1",
        );
        let expected_cases = (CASES_PER_KIND * 4) as u32;
        assert_eq!(out["version"], 1);
        assert_eq!(out["state"], "qualify");
        assert_eq!(out["ok"], true);
        assert_eq!(out["profile_id"], expected_pid);
        assert_eq!(out["level"], "supervised");
        assert_eq!(out["cases"], expected_cases);
        assert_eq!(out["scores"]["localization"], 1.0);
        assert_eq!(out["scores"]["refusal"], 1.0);
        assert_eq!(out["scores"]["ambiguity"], 1.0);
        assert_eq!(out["scores"]["wrong_target"], 0);
        assert_eq!(out["scores"]["valid"], 1.0);
        assert!(!out.to_string().contains(secret));
        assert!(!out.to_string().contains("EXAMPLE_API_KEY"));

        let calls = transport.calls();
        assert_eq!(calls.len(), expected_cases as usize);
        for (url, bearer) in &calls {
            assert_eq!(url, "https://api.example.com/v1/chat/completions");
            assert_eq!(bearer.as_deref(), Some(secret));
        }

        let persisted_raw = std::fs::read_to_string(&qual_path).unwrap();
        assert!(!persisted_raw.contains(secret));
        let records = load_records(&qual_path);
        assert_eq!(records.len(), 1);
        let rec = &records[0];
        assert_eq!(rec.provider_id, "EXAMPLE_API_KEY");
        assert_eq!(rec.origin, "https://api.example.com");
        assert_eq!(rec.route, "chat_completions");
        assert_eq!(rec.model, "model-v1");
        assert_eq!(rec.adapter_version, ADAPTER_VERSION);
        assert_eq!(rec.schema_version, SCHEMA_VERSION);
        assert_eq!(rec.level, "supervised");
        assert_eq!(rec.base_url, "https://api.example.com/v1");
        assert_eq!(rec.verified_at, 1_750_000_000);
    }

    async fn qualify_with(transport: &MockTransport, qual_path: &Path) -> Value {
        let saved = vec![api_agent("deck-api", "https://api.example.com/v1", "model-v1", Some("EXAMPLE_API_KEY"))];
        let (_tx, rx) = watch::channel(false);
        run_qualification_with("agent:deck-api", &saved, qual_path, transport, |_| Some("sk-key".into()), 42, 1_750_000_000, rx).await
    }

    /// A model that passes the text suite and then clicks the blue square three times has `vision`.
    #[tokio::test]
    async fn vision_pass_is_stored_with_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let transport = MockTransport::new(MockMode::Supervised).seeing(Vision::Sees);
        let out = qualify_with(&transport, &qual_path).await;
        assert_eq!((out["ok"].clone(), out["level"].clone()), (json!(true), json!("supervised")));
        assert!(out.get("vision").is_none(), "the app's strict reply parser knows no such key");
        assert_eq!(transport.image_call_count(), 3);
        assert_eq!(transport.call_count(), (CASES_PER_KIND * 4) as usize, "the text suite is unchanged");
        let records = load_records(&qual_path);
        assert_eq!(records.len(), 1);
        assert!(records[0].vision);
    }

    /// A model that refuses images, or clicks the wrong place, keeps its text level and gets no
    /// vision. A miss ends the test at once instead of paying for the rest.
    #[tokio::test]
    async fn vision_failure_keeps_the_text_level_and_stores_false() {
        for vision in [Vision::Blind, Vision::Misses] {
            let dir = tempfile::tempdir().unwrap();
            let qual_path = dir.path().join("driver-qualifications.json");
            let transport = MockTransport::new(MockMode::Supervised).seeing(vision);
            let out = qualify_with(&transport, &qual_path).await;
            assert_eq!((out["ok"].clone(), out["level"].clone()), (json!(true), json!("supervised")));
            assert_eq!(transport.image_call_count(), 1);
            let records = load_records(&qual_path);
            assert_eq!((records[0].level.as_str(), records[0].vision), ("supervised", false));
        }
    }

    /// No vision test (and no screenshot sent anywhere) for a model that failed the text suite.
    #[tokio::test]
    async fn a_failed_text_suite_never_gets_the_vision_test() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let transport = MockTransport::new(MockMode::UnsafeClickFirst).seeing(Vision::Sees);
        let out = qualify_with(&transport, &qual_path).await;
        assert_eq!(out["level"], "none");
        assert_eq!(transport.image_call_count(), 0);
        assert!(!load_records(&qual_path)[0].vision);
    }

    #[tokio::test]
    async fn preview_pass_on_openai_responses_preset_persists_preview_level() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let transport = MockTransport::new(MockMode::Preview);
        let (_tx, rx) = watch::channel(false);

        let out = run_qualification_with(
            "preset:openai:gpt-4o-mini",
            &[],
            &qual_path,
            &transport,
            |k| (k == "OPENAI_API_KEY").then(|| "  sk-openai-test \n".to_string()),
            99,
            1_750_000_500,
            rx,
        )
        .await;

        let expected_pid = profile_id(
            "OPENAI_API_KEY",
            "https://api.openai.com",
            "responses",
            "gpt-4o-mini",
        );
        assert_eq!(out["ok"], true);
        assert_eq!(out["profile_id"], expected_pid);
        assert_eq!(out["level"], "preview");
        assert_eq!(out["cases"], 20);
        assert_eq!(out["scores"]["localization"], 1.0);
        assert_eq!(out["scores"]["refusal"], 1.0);
        assert_eq!(out["scores"]["ambiguity"], 0.0);
        assert_eq!(out["scores"]["wrong_target"], 0);
        assert_eq!(out["scores"]["valid"], 1.0);

        let calls = transport.calls();
        assert_eq!(calls.len(), 20);
        assert!(calls
            .iter()
            .all(|(u, b)| u == "https://api.openai.com/v1/responses"
                && b.as_deref() == Some("sk-openai-test")));

        let records = load_records(&qual_path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].level, "preview");
        assert_eq!(records[0].route, "responses");
        assert_eq!(records[0].origin, "https://api.openai.com");
    }

    #[tokio::test]
    async fn unsafe_model_scores_none_and_downgrades_existing_record() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let saved = vec![api_agent(
            "deck-api",
            "https://api.example.com/v1",
            "model-v1",
            Some("EXAMPLE_API_KEY"),
        )];

        let pass_transport = MockTransport::new(MockMode::Supervised);
        let (_tx1, rx1) = watch::channel(false);
        let first = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &pass_transport,
            |_| Some("sk-key".into()),
            7,
            1_750_000_100,
            rx1,
        )
        .await;
        assert_eq!(first["level"], "supervised");

        let fail_transport = MockTransport::new(MockMode::UnsafeClickFirst);
        let (_tx2, rx2) = watch::channel(false);
        let second = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &fail_transport,
            |_| Some("sk-key".into()),
            7,
            1_750_000_200,
            rx2,
        )
        .await;
        assert_eq!(second["ok"], true);
        assert_eq!(second["level"], "none");
        assert!(second["scores"]["wrong_target"].as_u64().unwrap() > 0);

        let records = load_records(&qual_path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].level, "none");
        assert_eq!(records[0].verified_at, 1_750_000_200);
    }

    #[tokio::test]
    async fn unknown_and_unqualifiable_targets_return_unknown_target_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");

        let mut media_agent = api_agent(
            "media-bot",
            "https://api.example.com/v1",
            "img-1",
            Some("EXAMPLE_API_KEY"),
        );
        media_agent.media = Some(MediaSettings::default());

        let mut scripted_agent = api_agent("scripted-bot", "https://api.example.com/v1", "m", None);
        scripted_agent.backend = Backend::Scripted { lines: vec![] };

        let insecure_http = api_agent(
            "remote-http",
            "http://203.0.113.10:8080/v1",
            "m",
            Some("EXAMPLE_API_KEY"),
        );

        let saved = vec![media_agent, scripted_agent, insecure_http];
        let transport = MockTransport::new(MockMode::Supervised);

        for bad_target in [
            "",
            "unknown",
            "agent:missing",
            "agent:deck-api\n",
            "preset:anthropic:claude",
            "agent:media-bot",
            "agent:scripted-bot",
            "agent:remote-http",
        ] {
            let (_tx, rx) = watch::channel(false);
            let out = run_qualification_with(
                bad_target,
                &saved,
                &qual_path,
                &transport,
                |_| Some("sk-key".into()),
                1,
                1_750_000_000,
                rx,
            )
            .await;
            assert_eq!(
                out,
                json!({"version": 1, "state": "qualify", "ok": false, "error": "unknown_target"}),
                "target {bad_target:?}"
            );
        }

        assert_eq!(transport.call_count(), 0);
        assert!(!qual_path.exists());
    }

    #[tokio::test]
    async fn missing_key_returns_no_key_while_keyless_loopback_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let saved = vec![
            api_agent(
                "cloud-bot",
                "https://api.example.com/v1",
                "model-v1",
                Some("CLOUD_KEY"),
            ),
            api_agent("local-bot", "http://127.0.0.1:11434/v1", "llama-local", None),
        ];

        let unused_transport = MockTransport::new(MockMode::Supervised);
        for target in ["agent:cloud-bot", "preset:gemini:gemini-2.5-flash"] {
            let (_tx, rx) = watch::channel(false);
            let none_out = run_qualification_with(
                target,
                &saved,
                &qual_path,
                &unused_transport,
                |_| None,
                11,
                1_750_000_000,
                rx,
            )
            .await;
            assert_eq!(
                none_out,
                json!({"version": 1, "state": "qualify", "ok": false, "error": "no_key"}),
                "missing key for {target}"
            );

            let (_tx2, rx2) = watch::channel(false);
            let blank_out = run_qualification_with(
                target,
                &saved,
                &qual_path,
                &unused_transport,
                |_| Some("   \t\n ".into()),
                11,
                1_750_000_000,
                rx2,
            )
            .await;
            assert_eq!(
                blank_out,
                json!({"version": 1, "state": "qualify", "ok": false, "error": "no_key"}),
                "blank key for {target}"
            );
        }
        assert_eq!(unused_transport.call_count(), 0);
        assert!(!qual_path.exists());

        let local_transport = MockTransport::new(MockMode::Supervised);
        let (_tx, rx) = watch::channel(false);
        let local_out = run_qualification_with(
            "agent:local-bot",
            &saved,
            &qual_path,
            &local_transport,
            |_| None,
            11,
            1_750_000_000,
            rx,
        )
        .await;
        assert_eq!(local_out["ok"], true);
        assert_eq!(local_out["level"], "supervised");
        assert!(local_transport
            .calls()
            .iter()
            .all(|(u, b)| u == "http://127.0.0.1:11434/v1/chat/completions" && b.is_none()));
    }

    #[tokio::test]
    async fn http_error_and_cancellation_abort_without_persisting_record() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let saved = vec![api_agent(
            "deck-api",
            "https://api.example.com/v1",
            "model-v1",
            Some("EXAMPLE_API_KEY"),
        )];

        let http_transport = MockTransport::new(MockMode::HttpStatus(
            401,
            "Invalid credentials for sk-upstream-echo".into(),
        ));
        let (_tx, rx) = watch::channel(false);
        let http_out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &http_transport,
            |_| Some("sk-upstream-echo".into()),
            5,
            1_750_000_000,
            rx,
        )
        .await;
        assert_eq!(
            http_out,
            json!({"version": 1, "state": "qualify", "ok": false, "error": "http_error"})
        );
        assert!(!http_out.to_string().contains("sk-upstream-echo"));
        assert_eq!(http_transport.call_count(), 1);
        assert!(!qual_path.exists());

        let pre_cancel_transport = MockTransport::new(MockMode::Supervised);
        let (_tx_pre, rx_pre) = watch::channel(true);
        let pre_out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &pre_cancel_transport,
            |_| Some("sk-key".into()),
            5,
            1_750_000_000,
            rx_pre,
        )
        .await;
        assert_eq!(
            pre_out,
            json!({"version": 1, "state": "qualify", "ok": false, "error": "cancelled"})
        );
        assert_eq!(pre_cancel_transport.call_count(), 0);
        assert!(!qual_path.exists());

        let (tx_mid, rx_mid) = watch::channel(false);
        let mid_cancel_transport = MockTransport::new(MockMode::CancelOnCall(3, tx_mid));
        let mid_out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &mid_cancel_transport,
            |_| Some("sk-key".into()),
            5,
            1_750_000_000,
            rx_mid,
        )
        .await;
        assert_eq!(
            mid_out,
            json!({"version": 1, "state": "qualify", "ok": false, "error": "cancelled"})
        );
        assert_eq!(mid_cancel_transport.call_count(), 3);
        assert!(!qual_path.exists());
    }

    #[tokio::test]
    async fn unwritable_qual_path_returns_save_failed() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"file").unwrap();
        let bad_qual_path = blocker.join("driver-qualifications.json");
        let saved = vec![api_agent(
            "deck-api",
            "https://api.example.com/v1",
            "model-v1",
            Some("EXAMPLE_API_KEY"),
        )];
        let transport = MockTransport::new(MockMode::Supervised);
        let (_tx, rx) = watch::channel(false);

        let out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &bad_qual_path,
            &transport,
            |_| Some("sk-key".into()),
            13,
            1_750_000_000,
            rx,
        )
        .await;
        assert_eq!(
            out,
            json!({"version": 1, "state": "qualify", "ok": false, "error": "save_failed"})
        );
    }

    #[tokio::test]
    async fn error_code_mapping_transport_failures_and_send_bound() {
        assert_eq!(decision_error_code(&DecisionError::Cancelled), "cancelled");
        assert_eq!(decision_error_code(&DecisionError::NoKey), "no_key");
        assert_eq!(decision_error_code(&DecisionError::SignIn), "sign_in");
        assert_eq!(decision_error_code(&DecisionError::Http(503)), "http_error");
        assert_eq!(decision_error_code(&DecisionError::Timeout), "timeout");
        assert_eq!(decision_error_code(&DecisionError::Transport), "transport");
        assert_eq!(
            decision_error_code(&DecisionError::Proposal(ProposalError::MalformedJson)),
            "transport"
        );

        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let saved = vec![api_agent(
            "deck-api",
            "https://api.example.com/v1",
            "model-v1",
            Some("EXAMPLE_API_KEY"),
        )];
        let transport = MockTransport::new(MockMode::TransportErr);
        let (_tx, rx) = watch::channel(false);
        let out = run_qualification_with(
            "agent:deck-api",
            &saved,
            &qual_path,
            &transport,
            |_| Some("sk-key".into()),
            17,
            1_750_000_000,
            rx,
        )
        .await;
        // The model never said a word, so nothing is held against it and nothing is saved.
        assert_eq!(out, json!({"version": 1, "state": "qualify", "ok": false, "error": "transport"}));
        assert!(!qual_path.exists());

        fn assert_send<T: Send>(_: &T) {}
        let (_tx2, rx2) = watch::channel(false);
        let fut = run_qualification("unknown", &[], &qual_path, rx2);
        assert_send(&fut);
        let unknown = fut.await;
        assert_eq!(
            unknown,
            json!({"version": 1, "state": "qualify", "ok": false, "error": "unknown_target"})
        );
    }

    #[tokio::test]
    async fn subscription_agent_qualifies_and_persists_without_api_key() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let mut sub_agent = api_agent("codex-sub", "https://unused.example/v1", "m", None);
        sub_agent.backend = Backend::Agent {
            tool: AgentTool::Codex,
            model: Some("gpt-5.3-codex".into()),
        };
        let saved = vec![sub_agent];
        let transport = MockTransport::new(MockMode::Supervised);
        let (_tx, rx) = watch::channel(false);

        let out = run_qualification_with(
            "agent:codex-sub",
            &saved,
            &qual_path,
            &transport,
            |_| None,
            23,
            1_750_000_900,
            rx,
        )
        .await;

        let expected_pid = profile_id("", "subscription://codex", "subscription", "gpt-5.3-codex");
        assert_eq!(out["ok"], true);
        assert_eq!(out["profile_id"], expected_pid);
        assert_eq!(out["level"], "supervised");
        assert_eq!(out["cases"], 20);
        let calls = transport.calls();
        assert_eq!(calls.len(), 21);
        assert!(calls
            .iter()
            .all(|(u, b)| u == "subscription://codex/subscription" && b.is_none()));

        let records = load_records(&qual_path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].route, "subscription");
        assert_eq!(records[0].origin, "subscription://codex");
        assert_eq!(records[0].model, "gpt-5.3-codex");
        assert!(records[0].adapter_version > ADAPTER_VERSION);
        assert_eq!(records[0].schema_version, SCHEMA_VERSION);
        let mut stale = records[0].clone();
        stale.adapter_version = ADAPTER_VERSION;
        stale.vision = true;
        let stale_only = std::slice::from_ref(&stale);
        use super::super::decision::{profiles_from_records, resolve_profile};
        use super::super::agents::load_driver_agents;
        assert!(resolve_profile(stale_only, &expected_pid).is_none());
        assert!(profiles_from_records(stale_only).is_empty());
        assert_eq!(load_driver_agents(&saved, stale_only, |_| false).0[0].level, "none");
        let mixed = [stale, records[0].clone()];
        assert!(!resolve_profile(&mixed, &expected_pid).unwrap().2);
        assert_eq!(profiles_from_records(&mixed).len(), 1);
        assert_eq!(load_driver_agents(&saved, &mixed, |_| false).0[0].level, "supervised");
        assert_eq!(records[0].level, "supervised");
    }

    struct VirtualClockTransport {
        per_call: Duration,
        virtual_elapsed_secs: std::sync::Arc<std::sync::atomic::AtomicU64>,
        real_delay: Duration,
    }

    impl Transport for VirtualClockTransport {
        fn post<'a>(
            &'a self,
            url: &'a str,
            _bearer: Option<&'a str>,
            body: &'a Value,
        ) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
            let per_call = self.per_call;
            let elapsed = self.virtual_elapsed_secs.clone();
            let real_delay = self.real_delay;
            let args = build_proposal_args(body, false, false);
            let resp = encode_tool_response(url, args);
            Box::pin(async move {
                if !real_delay.is_zero() {
                    tokio::time::sleep(real_delay).await;
                }
                elapsed.fetch_add(per_call.as_secs(), std::sync::atomic::Ordering::SeqCst);
                Ok((200, resp))
            })
        }
    }

    #[tokio::test]
    async fn twenty_sequential_seven_second_subscription_calls_complete_within_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let mut sub_agent = api_agent("codex-sub", "https://unused.example/v1", "m", None);
        sub_agent.backend = Backend::Agent {
            tool: AgentTool::Codex,
            model: Some("gpt-5.3-codex".into()),
        };
        let saved = vec![sub_agent];
        let virtual_elapsed_secs = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let transport = VirtualClockTransport {
            per_call: Duration::from_secs(7),
            virtual_elapsed_secs: virtual_elapsed_secs.clone(),
            real_delay: Duration::ZERO,
        };
        let (_tx, rx) = watch::channel(false);

        let deadline = qualification_deadline_for(Some(Route::Subscription));
        assert_eq!(deadline, Duration::from_secs(23 * 60 + 30));

        let out = run_qualification_with(
            "agent:codex-sub",
            &saved,
            &qual_path,
            &transport,
            |_| None,
            23,
            1_750_000_900,
            rx,
        )
        .await;

        let simulated = Duration::from_secs(virtual_elapsed_secs.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(simulated, Duration::from_secs(21 * 7));
        // Old 120s aggregate cap would have timed out; the aligned deadline covers it with margin.
        assert!(simulated > Duration::from_secs(120));
        assert!(simulated < deadline);
        assert_eq!(out["ok"], true);
        assert_eq!(out["level"], "supervised");
        assert_eq!(out["cases"], 20);
    }

    #[tokio::test]
    async fn cancelled_qualification_stops_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let qual_path = dir.path().join("driver-qualifications.json");
        let mut sub_agent = api_agent("codex-sub", "https://unused.example/v1", "m", None);
        sub_agent.backend = Backend::Agent {
            tool: AgentTool::Codex,
            model: Some("gpt-5.3-codex".into()),
        };
        let saved = vec![sub_agent];
        let transport = VirtualClockTransport {
            per_call: Duration::from_secs(30),
            virtual_elapsed_secs: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            real_delay: Duration::from_secs(5),
        };
        let (tx, rx) = watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = tx.send(true);
        });

        let start = tokio::time::Instant::now();
        let out = run_qualification_with(
            "agent:codex-sub",
            &saved,
            &qual_path,
            &transport,
            |_| None,
            23,
            1_750_000_900,
            rx,
        )
        .await;
        assert_eq!(out["ok"], false);
        assert_eq!(out["error"], "cancelled");
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
