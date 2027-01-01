//! A single text-only Responses call. The caller owns the credential lookup,
//! admission, and settlement. No provider discovery or ordinary chat fallback.
use super::{apply_speed, cost_micros, is_direct_openai};
use apex_core::{Backend, ParticipantConfig, Reply};
use reqwest::{header, Client, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use std::{future::Future, io, time::Duration};
use tokio::sync::oneshot;
use tokio::time::{timeout_at, Instant};

const LIMIT: Duration = Duration::from_secs(120);
const MAX_BODY: usize = 4 * 1024 * 1024;
const UNSUPPORTED: &str = "Shared replies require a direct OpenAI text API profile.";
const FAILED: &str = "Could not confirm the shared reply.";

/// Check this before resolving the credential. A CLI with the same nominal
/// host, a different key binding, and a custom gateway are all ineligible.
pub fn key_name(profile: &ParticipantConfig) -> Result<&str, String> {
    let Backend::OpenAiCompatible {
        base_url,
        model,
        api_key_env: Some(name),
    } = &profile.backend
    else {
        return Err(UNSUPPORTED.into());
    };
    if !is_direct_openai(base_url)
        || !crate::known_apis::usable_without_agent(base_url, Some(name))
        || profile.media.is_some()
        || model.is_empty()
        || model.trim() != model
        || model.chars().any(char::is_control)
        || crate::cached_model_kind(base_url, Some(name), model)
            .is_some_and(|kind| kind != crate::ModelKind::Text)
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(name)
}

fn encode(profile: &ParticipantConfig, system: &str, question: &str) -> Result<Vec<u8>, String> {
    key_name(profile)?;
    let Backend::OpenAiCompatible {
        base_url, model, ..
    } = &profile.backend
    else {
        return Err(UNSUPPORTED.into());
    };
    if system.trim().is_empty() || question.trim().is_empty() {
        return Err(FAILED.into());
    }
    // Literal text only. There is no attachment resolution, tool registry,
    // conversation ID or second turn in this transport.
    let mut body = json!({
        "model": model, "stream": false,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": question}
        ]
    });
    if let Some(effort) = profile
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body["reasoning_effort"] = json!(effort);
    }
    apply_speed(&mut body, base_url, profile.speed);
    let mut wire = crate::responses::request(&body).map_err(|_| FAILED)?;
    // There is no later round that can consume encrypted reasoning.
    wire.as_object_mut().ok_or(FAILED)?.remove("include");
    let bytes = serde_json::to_vec(&wire).map_err(|_| FAILED)?;
    if bytes.len() > MAX_BODY {
        return Err(FAILED.into());
    }
    Ok(bytes)
}

fn client() -> Result<Client, String> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| FAILED.into())
}

/// Single use. Preparing the request performs no network I/O.
pub struct Prepared {
    request: RequestBuilder,
    bytes: Vec<u8>,
}

pub fn prepare(
    profile: &ParticipantConfig,
    system: &str,
    question: &str,
    credential: &str,
) -> Result<Prepared, String> {
    let bytes = encode(profile, system, question)?;
    if credential.is_empty() || !credential.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Missing or invalid shared reply credential.".into());
    }
    let request = client()?
        .post("https://api.openai.com/v1/responses")
        .bearer_auth(credential);
    Ok(Prepared { request, bytes })
}

/// Exercise the complete request from a disposable Host. No credential
/// lookup, authority header, selectable host, proxy or redirect.
#[cfg(feature = "test-support")]
pub fn prepare_loopback(
    profile: &ParticipantConfig,
    system: &str,
    question: &str,
    port: u16,
) -> Result<Prepared, String> {
    if port == 0 {
        return Err("Test provider unavailable".into());
    }
    let bytes = encode(profile, system, question)?;
    let request = client()?.post(format!("http://127.0.0.1:{port}/v1/responses"));
    Ok(Prepared { request, bytes })
}

/// A single synchronous release to the waiting request body. Dropping this
/// without release causes the body to fail without yielding any prompt bytes.
pub struct Handoff {
    sender: oneshot::Sender<Vec<u8>>,
    bytes: Vec<u8>,
    deadline: Instant,
}

impl Handoff {
    pub fn release(self) -> Result<(), String> {
        self.release_after(|| Ok(()))
    }

    /// Avoid consuming a durable send reservation when the transport has
    /// already expired. After reservation, even an uncertain handoff is final.
    pub fn release_after(self, reserve: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        if Instant::now() >= self.deadline || self.sender.is_closed() {
            return Err(FAILED.into());
        }
        reserve()?;
        if Instant::now() >= self.deadline {
            return Err(FAILED.into());
        }
        self.sender.send(self.bytes).map_err(|_| FAILED.into())
    }
}

impl Prepared {
    /// Check authority before calling this method because connection setup
    /// can send headers. Recheck it in admit when the transport needs the
    /// body. Mark the claim dispatched immediately on successful release,
    /// before awaiting anything else. Delivery is uncertain from then on.
    pub async fn send<Fut>(self, admit: impl FnOnce(Handoff) -> Fut) -> Result<Reply, String>
    where
        Fut: Future<Output = Result<(), String>>,
    {
        let deadline = Instant::now() + LIMIT;
        timeout_at(deadline, async move {
            let (needed, ready) = oneshot::channel();
            let (sender, receive) = oneshot::channel::<Vec<u8>>();
            let body = reqwest::Body::wrap_stream(futures::stream::once(async move {
                needed.send(()).map_err(|_| io::Error::other(FAILED))?;
                receive.await.map_err(|_| io::Error::other(FAILED))
            }));
            let sending = self
                .request
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_LENGTH, self.bytes.len())
                .body(body)
                .send();
            tokio::pin!(sending);
            let admission = async move {
                ready.await.map_err(|_| FAILED)?;
                admit(Handoff {
                    sender,
                    bytes: self.bytes,
                    deadline,
                })
                .await
            };
            // A transport failure or early response must never authorize
            // the prompt. No detached task owns the admission callback.
            tokio::select! {
                biased;
                _ = &mut sending => return Err(FAILED.to_owned()),
                result = admission => result?,
            }
            let mut response = sending.await.map_err(|_| FAILED)?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
                if chunk.len() > MAX_BODY - bytes.len() {
                    return Err(FAILED.into());
                }
                bytes.extend_from_slice(&chunk);
            }
            decode(response.status(), &bytes)
        })
        .await
        .map_err(|_| FAILED.to_owned())?
    }
}

fn answer(raw: &Value) -> Option<String> {
    if raw["status"] != "completed"
        || !raw["error"].is_null()
        || !raw["incomplete_details"].is_null()
    {
        return None;
    }
    // The general Responses bridge also translates partial answers and
    // combines multiple messages. Only one finished message belongs here.
    let mut messages = raw["output"]
        .as_array()?
        .iter()
        .filter(|item| item["type"] != "reasoning");
    let item = messages.next()?;
    if messages.next().is_some()
        || item["type"] != "message"
        || item["role"] != "assistant"
        || (!item["status"].is_null() && item["status"] != "completed")
        || (!item["phase"].is_null() && item["phase"] != "final_answer")
    {
        return None;
    }
    let completion = crate::responses::completion(raw).ok()?;
    let choice = &completion["choices"][0];
    let message = &choice["message"];
    if choice["finish_reason"] != "stop" || !message["refusal"].is_null() {
        return None;
    }
    Some(message["content"].as_str()?.to_owned())
}

fn decode(status: StatusCode, bytes: &[u8]) -> Result<Reply, String> {
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| FAILED)?;
    // A failed or incomplete answer may still have been billed. Never
    // substitute a price lookup for the provider's actual usage report.
    let accounting = crate::responses::accounting(&raw).unwrap_or_default();
    let usage = &accounting["usage"];
    let reported = raw["cost"]["usd"]
        .as_f64()
        .or_else(|| usage["cost"].as_f64())
        .filter(|v| v.is_finite() && *v >= 0.0);
    let mut reply = Reply {
        input_tokens: usage["prompt_tokens"].as_u64(),
        output_tokens: usage["completion_tokens"].as_u64(),
        cached_input_tokens: usage["prompt_tokens_details"]["cached_tokens"].as_u64(),
        // Micros must round-trip through the application's JSON numbers.
        cost_micros: cost_micros(reported, None, None, None, None)
            .filter(|micros| *micros < (1 << 53)),
        ..Default::default()
    };
    if status == StatusCode::OK {
        reply.text = answer(&raw).unwrap_or_default();
    }
    if reply.text.trim().is_empty()
        && reply.input_tokens.is_none()
        && reply.output_tokens.is_none()
        && reply.cost_micros.is_none()
    {
        return Err(FAILED.into());
    }
    Ok(reply)
}

#[cfg(test)]
mod tests;
