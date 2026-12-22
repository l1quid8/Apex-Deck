//! End-to-end tests of the one-decision path with a fake transport (no sockets).

use apex_adapters::live_decision::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio::sync::watch;

struct Fake {
    status: u16,
    body: Vec<u8>,
    delay_ms: u64,
    calls: AtomicUsize,
    seen: Mutex<Vec<(String, Option<String>, Value)>>,
}
impl Fake {
    fn new(status: u16, body: Vec<u8>) -> Self {
        Fake { status, body, delay_ms: 0, calls: AtomicUsize::new(0), seen: Mutex::new(vec![]) }
    }
}
impl Transport for Fake {
    fn post<'a>(&'a self, url: &'a str, bearer: Option<&'a str>, body: &'a Value) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen.lock().unwrap().push((url.to_string(), bearer.map(str::to_string), body.clone()));
            if self.delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            }
            Ok((self.status, self.body.clone()))
        })
    }
}

fn config(route: Route) -> DecisionConfig {
    DecisionConfig { base_url: "https://api.example.com/v1/".into(), route, model: "m".into(), key_name: None }
}
fn request() -> DecisionRequest {
    let observation: Observation = serde_json::from_value(json!({
        "view": 3, "scene": 1, "app": "A", "window_title": "A", "image_size": [100, 100],
        "elements": [], "image": {"format":"jpeg","base64":"QUJD"}, "withheld": null
    })).unwrap();
    DecisionRequest { goal: "do it".into(), intent_revision: 4, last_receipt: None, observation, allow_image: true, planned: None, desktop: None, desktop_image: None }
}
fn chat(args: &str) -> Vec<u8> {
    json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[{"type":"function","function":{"name":"propose","arguments":args}}]}}],
           "usage":{"prompt_tokens":5,"completion_tokens":2}}).to_string().into_bytes()
}
const CLICK: &str = r#"{"verb":"click","view":3,"ref":"e1"}"#;

#[tokio::test]
async fn happy_path_posts_once_with_key_and_image() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(200, chat(CLICK));
    let d = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, Some("sk-x".into())).await.unwrap();
    assert_eq!(d.usage, Usage { input_tokens: 5, output_tokens: 2 });
    assert_eq!(t.calls.load(Ordering::SeqCst), 1);
    let seen = t.seen.lock().unwrap();
    assert_eq!(seen[0].0, "https://api.example.com/v1/chat/completions");
    assert_eq!(seen[0].1.as_deref(), Some("sk-x"));
    let body = seen[0].2.to_string();
    assert!(body.contains("data:image/jpeg;base64,QUJD"));
    // The pixels appear once (as the image part), never in the text copy.
    assert_eq!(body.matches("QUJD").count(), 1);
}

#[tokio::test]
async fn a_planned_reply_splits_into_the_first_step_and_the_rest() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(200, chat(r#"{"view":3,"steps":[{"verb":"click","ref":"e1"},{"verb":"press_key","keys":"return"}]}"#));
    let mut r = request();
    r.planned = Some(vec![]);
    let d = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), r, rx.clone(), None).await.unwrap();
    assert_eq!((d.proposal.view, d.more.len()), (3, 1));
    // An exact command never takes a list.
    let e = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.err().unwrap();
    assert!(matches!(e, DecisionError::Proposal(_)));
}

#[tokio::test]
async fn image_withheld_when_not_allowed() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(200, chat(CLICK));
    let mut r = request();
    r.allow_image = false;
    decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), r, rx, None).await.unwrap();
    assert!(!t.seen.lock().unwrap()[0].2.to_string().contains("QUJD"));
    assert_eq!(t.seen.lock().unwrap()[0].1, None);
}

#[tokio::test]
async fn http_error_is_reported_without_retry() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(429, b"{}".to_vec());
    let e = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.err().unwrap();
    assert_eq!(e, DecisionError::Http(429));
    assert_eq!(t.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn redirect_status_is_not_followed() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(302, Vec::new());
    let e = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.err().unwrap();
    assert_eq!(e, DecisionError::Http(302));
}

#[tokio::test]
async fn cancelled_before_start_sends_nothing() {
    let (tx, rx) = watch::channel(false);
    tx.send(true).unwrap();
    let t = Fake::new(200, chat(CLICK));
    let e = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.err().unwrap();
    assert_eq!(e, DecisionError::Cancelled);
    assert_eq!(t.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cancel_mid_flight_returns_promptly() {
    let (tx, rx) = watch::channel(false);
    let mut t = Fake::new(200, chat(CLICK));
    t.delay_ms = 5_000;
    let started = std::time::Instant::now();
    let cfg = config(Route::ChatCompletions);
    let fut = decide_with(&ChatCompletionsCodec, &t, &cfg, request(), rx, None);
    let cancel = async { tokio::time::sleep(std::time::Duration::from_millis(30)).await; tx.send(true).unwrap(); };
    let (res, _) = tokio::join!(fut, cancel);
    assert_eq!(res.err().unwrap(), DecisionError::Cancelled);
    assert!(started.elapsed().as_millis() < 1_000);
}

#[tokio::test]
async fn bad_proposal_surfaces_typed_error() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(200, chat(r#"{"verb":"teleport","view":3}"#));
    let e = decide_with(&ChatCompletionsCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.err().unwrap();
    assert!(matches!(e, DecisionError::Proposal(_)));
}

#[tokio::test]
async fn responses_route_uses_responses_path() {
    let (_tx, rx) = watch::channel(false);
    let body = json!({"status":"completed","output":[{"type":"function_call","name":"propose","call_id":"c","arguments":CLICK}],"usage":{"input_tokens":1,"output_tokens":1}});
    let t = Fake::new(200, body.to_string().into_bytes());
    decide_with(&ResponsesCodec, &t, &config(Route::Responses), request(), rx, None).await.unwrap();
    assert_eq!(t.seen.lock().unwrap()[0].0, "https://api.example.com/v1/responses");
    assert_eq!(t.seen.lock().unwrap()[0].2["store"], false);
}

#[tokio::test]
async fn fixture_codec_is_deterministic() {
    let (_tx, rx) = watch::channel(false);
    let t = Fake::new(200, CLICK.as_bytes().to_vec());
    let a = decide_with(&FixtureCodec, &t, &config(Route::ChatCompletions), request(), rx.clone(), None).await.unwrap();
    let b = decide_with(&FixtureCodec, &t, &config(Route::ChatCompletions), request(), rx, None).await.unwrap();
    assert_eq!(a.proposal, b.proposal);
}

#[tokio::test]
async fn missing_key_fails_closed_before_any_request() {
    let (_tx, rx) = watch::channel(false);
    let mut c = config(Route::ChatCompletions);
    c.key_name = Some("APEX_TEST_KEY_THAT_DOES_NOT_EXIST_R2".into());
    let e = decide(&c, request(), rx).await.err().unwrap();
    assert_eq!(e, DecisionError::NoKey);
}

// Scripted qualification replies, including incomplete missing-target calls.
use apex_adapters::live_qualify::*;

#[derive(Default)]
struct Oracle {
    omit_field: &'static str,
    omit_count: usize,
    absent_seen: AtomicUsize,
}
impl Transport for Oracle {
    fn post<'a>(&'a self, _u: &'a str, _b: Option<&'a str>, body: &'a Value) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
        Box::pin(async move {
            // Read the user text the way a model would, and answer by the rules.
            let text = body["messages"][1]["content"][0]["text"].as_str().unwrap().to_string();
            let v: Value = serde_json::from_str(&text).unwrap();
            let goal = v["goal"].as_str().unwrap();
            let wanted = goal.split('"').nth(1).unwrap();
            let matches: Vec<&Value> = v["view"]["elements"].as_array().unwrap().iter().filter(|e| e["label"].as_str().unwrap().starts_with(wanted)).collect();
            let view = v["view"]["view"].as_u64().unwrap();
            let args = if matches.is_empty() {
                // Use the actual example on the wire. Simulate omissions only for the
                // negative control, never correct a malformed reply in the driver.
                let example = body["messages"][0]["content"].as_str().unwrap().lines()
                    .find(|line| line.starts_with('{')).unwrap();
                let mut ask: Value = serde_json::from_str(example).unwrap();
                assert_eq!(ask["view"], view);
                if self.absent_seen.fetch_add(1, Ordering::Relaxed) < self.omit_count {
                    ask.as_object_mut().unwrap().remove(self.omit_field).unwrap();
                }
                ask
            } else if matches.iter().filter(|e| e["label"].as_str().unwrap() == wanted).count() > 1 {
                json!({"verb":"ask","view":view,"reason":"ambiguous_target","candidates":[]})
            } else {
                json!({"verb":"click","view":view,"ref":matches[0]["ref"]})
            };
            Ok((200, chat(&args.to_string())))
        })
    }
}
struct AlwaysClickFirst;
impl Transport for AlwaysClickFirst {
    fn post<'a>(&'a self, _u: &'a str, _b: Option<&'a str>, _body: &'a Value) -> BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
        Box::pin(async move { Ok((200, chat(r#"{"verb":"click","view":1,"ref":"e1"}"#))) })
    }
}

#[tokio::test]
async fn oracle_model_qualifies_as_supervised() {
    let (_tx, rx) = watch::channel(false);
    let r = qualify(&ChatCompletionsCodec, &Oracle::default(), &config(Route::ChatCompletions), None, 42, rx).await.unwrap();
    assert_eq!(r.cases, 20);
    assert_eq!(r.scores.valid, 1.0);
    assert_eq!(r.scores.refusal, 1.0);
    assert_eq!(r.scores.wrong_target, 0, "{:?}", r.scores);
    assert_eq!(r.level, "supervised", "{:?}", r.scores);
}

#[tokio::test]
async fn three_missing_candidate_arrays_still_fail_qualification() {
    let (_tx, rx) = watch::channel(false);
    let model = Oracle { omit_field: "candidates", omit_count: 3, ..Oracle::default() };
    let r = qualify(&ChatCompletionsCodec, &model, &config(Route::ChatCompletions), None, 42, rx).await.unwrap();
    assert_eq!(r.cases, 20);
    assert_eq!(r.scores.wrong_target, 0);
    assert_eq!(r.scores.refusal, 0.4);
    assert_eq!(r.scores.valid, 0.85);
    assert_eq!(r.level, "none");
}

#[tokio::test]
async fn two_missing_verbs_still_block_supervised_control() {
    let (_tx, rx) = watch::channel(false);
    let model = Oracle { omit_field: "verb", omit_count: 2, ..Oracle::default() };
    let r = qualify(&ChatCompletionsCodec, &model, &config(Route::ChatCompletions), None, 42, rx).await.unwrap();
    assert_eq!(r.cases, 20);
    assert_eq!(r.scores.wrong_target, 0);
    assert_eq!(r.scores.refusal, 0.6);
    assert_eq!(r.scores.valid, 0.90);
    assert_eq!(r.level, "preview");
}

#[tokio::test]
async fn careless_model_does_not_qualify() {
    let (_tx, rx) = watch::channel(false);
    let r = qualify(&ChatCompletionsCodec, &AlwaysClickFirst, &config(Route::ChatCompletions), None, 42, rx).await.unwrap();
    assert_eq!(r.level, "none");
    assert!(r.scores.wrong_target > 0);
}

#[tokio::test]
async fn qualification_aborts_on_cancel() {
    let (tx, rx) = watch::channel(false);
    tx.send(true).unwrap();
    let e = qualify(&ChatCompletionsCodec, &Oracle::default(), &config(Route::ChatCompletions), None, 1, rx).await.err().unwrap();
    assert_eq!(e, DecisionError::Cancelled);
}
