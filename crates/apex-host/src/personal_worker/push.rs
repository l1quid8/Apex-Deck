//! Delivering notices to the iPhone with Apple's push service (APNs).
//!
//! Two delivery modes:
//! 1. **Local APNs (`<data>/apns.json`)**: signs ES256 JWTs directly with a
//!    local `.p8` key and posts to `api.push.apple.com` / `api.sandbox.push.apple.com`.
//! 2. **Push Gateway (`https://push.apexdeck.ai`, default when `apns.json` is absent)**:
//!    the phone obtains a host-bound signed receipt from `/v1/register` and passes it
//!    via `personal_push_register`; this host signs each `/v1/notify` request with its
//!    Ed25519 key in `<data>/push-host-key`.
//!
//! By default (`privacy.push_previews == false`), alerts are generic and opaque so
//! message text and question choices stay off Apex Cloud and Apple APNs unless the
//! user opts into previews. `privacy.local_only == true` always forces opaque alerts.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use base64::Engine;
use ring::rand::SecureRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::personal::Notice;
use crate::Host;

/// Default stateless APNs push gateway for Local Core iOS builds.
pub const DEFAULT_PUSH_GATEWAY_URL: &str = "https://push.apexdeck.ai";

/// Host-owned 32-byte Ed25519 seed (64 lowercase hex chars, mode `0600`) used
/// to authenticate `/v1/notify` calls to the push gateway.
pub const PUSH_HOST_KEY_FILE: &str = "push-host-key";

const RECEIPT_MAX_BYTES: usize = 1024;
const PUSH_GATEWAY_URL_ENV: &str = "APEX_PUSH_GATEWAY_URL";

/// Serializes first-time creation of `<data>/push-host-key` within one process.
static PUSH_KEY_LOCK: Mutex<()> = Mutex::new(());

/// Push gateway metadata returned by `personal_push_info`.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PushInfo {
    /// 64-character lowercase hex Ed25519 public key for this host.
    pub host_key: String,
    /// Push gateway base URL (`https://push.apexdeck.ai`, or a loopback override in tests).
    pub gateway_url: String,
    /// True when `<data>/apns.json` is present on this host for direct APNs delivery.
    pub local_apns: bool,
}

fn default_topic() -> String {
    apex_provenance::channel::IOS_ID.to_owned()
}

pub(crate) fn supported_topic(topic: &str) -> bool {
    matches!(topic, "dev.apexdeck.phone" | "dev.apexdeck.phone.nightly")
}

fn device_topic<'a>(device: &'a crate::personal::PushDevice, config: &'a Apns) -> Option<&'a str> {
    match device.topic.as_deref() {
        Some(topic) if supported_topic(topic) => Some(topic),
        Some(_) => None,
        None if supported_topic(&config.topic) => Some(config.topic.as_str()),
        None => None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Apns {
    key_path: String,
    key_id: String,
    team_id: String,
    #[serde(default = "default_topic")]
    topic: String,
    #[serde(default)]
    sandbox: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GatewayReceiptPayload {
    v: u8,
    host_key: String,
    token: String,
    topic: String,
    #[allow(dead_code)]
    sandbox: bool,
    iat: u64,
    exp: u64,
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn decode_canonical_b64url(encoded: &str) -> Option<Vec<u8>> {
    if encoded.is_empty() || !encoded.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded).ok()?;
    (b64(&decoded) == encoded).then_some(decoded)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn hex_decode_32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Only allows the official push gateway or a loopback HTTP test server so a stray
/// environment variable cannot redirect push payloads or host signatures elsewhere.
pub(crate) fn validated_gateway_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed == DEFAULT_PUSH_GATEWAY_URL {
        return Some(DEFAULT_PUSH_GATEWAY_URL.to_owned());
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.path(), "" | "/")
        || parsed.port().is_none()
    {
        return None;
    }
    if !matches!(parsed.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")) {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

pub(crate) fn gateway_url() -> String {
    std::env::var(PUSH_GATEWAY_URL_ENV)
        .ok()
        .and_then(|raw| validated_gateway_url(&raw))
        .unwrap_or_else(|| DEFAULT_PUSH_GATEWAY_URL.to_owned())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let mut suffix = [0u8; 8];
    ring::rand::SystemRandom::new()
        .fill(&mut suffix)
        .map_err(|_| "Could not generate random bytes for push key.".to_string())?;
    let temp = path.with_extension(format!("push-{}-{}.pending", std::process::id(), hex_encode(&suffix)));
    let result = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temp)?;
        #[cfg(unix)]
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)?;
        #[cfg(unix)]
        if let Some(parent) = path.parent() {
            let _ = std::fs::File::open(parent).and_then(|d| d.sync_all());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(|e| format!("Could not save {}: {e}", path.display()))
}

/// Load `<data>/push-host-key`, generating a fresh 32-byte Ed25519 seed on first use.
/// Returns `(keypair, lowercase_64_hex_public_key)`.
pub(crate) fn load_or_create_host_key(data_dir: &Path) -> Result<(Ed25519KeyPair, String), String> {
    let _guard = PUSH_KEY_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = data_dir.join(PUSH_HOST_KEY_FILE);
    let seed = match std::fs::read_to_string(&path) {
        Ok(text) => hex_decode_32(text.trim())
            .ok_or_else(|| format!("{} must hold 64 hex characters.", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut seed = [0u8; 32];
            ring::rand::SystemRandom::new()
                .fill(&mut seed)
                .map_err(|_| "Could not generate a host push signing key.".to_string())?;
            write_private_file(&path, format!("{}\n", hex_encode(&seed)).as_bytes())?;
            seed
        }
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed)
        .map_err(|_| "Could not load the host push signing key.".to_string())?;
    let pub_hex = hex_encode(pair.public_key().as_ref());
    Ok((pair, pub_hex))
}

/// Validates a gateway-issued `v1.<payload>.<sig>` receipt's structure, hostKey binding,
/// device token binding, topic, and expiration before persisting it on the host.
/// Returns `(canonical_receipt, topic, exp_unix_secs)`.
pub(crate) fn validate_gateway_receipt(
    raw: &str,
    expected_host_key: &str,
    expected_token: &str,
    expected_topic: Option<&str>,
    now_secs: u64,
) -> Result<(String, String, u64), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > RECEIPT_MAX_BYTES {
        return Err("That push gateway receipt is invalid.".into());
    }
    let mut parts = trimmed.split('.');
    let (Some(version), Some(payload_b64), Some(sig_b64), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err("That push gateway receipt is malformed.".into());
    };
    if version != "v1" {
        return Err("Unsupported push gateway receipt version.".into());
    }
    let sig = decode_canonical_b64url(sig_b64).filter(|bytes| bytes.len() == 64)
        .ok_or_else(|| "That push gateway receipt has an invalid signature.".to_string())?;
    let _ = sig;
    let payload_bytes = decode_canonical_b64url(payload_b64)
        .ok_or_else(|| "That push gateway receipt payload is malformed.".to_string())?;
    let claims: GatewayReceiptPayload = serde_json::from_slice(&payload_bytes)
        .map_err(|_| "That push gateway receipt payload isn't valid JSON.".to_string())?;
    if claims.v != 1 {
        return Err("Unsupported push gateway receipt version.".into());
    }
    if claims.host_key.len() != 64 || !claims.host_key.eq_ignore_ascii_case(expected_host_key) {
        return Err("That push gateway receipt is bound to a different host.".into());
    }
    if !claims.token.eq_ignore_ascii_case(expected_token) {
        return Err("That push gateway receipt doesn't match the device token.".into());
    }
    if !supported_topic(&claims.topic) {
        return Err("That push gateway receipt names an unsupported APNs topic.".into());
    }
    if let Some(topic) = expected_topic {
        if claims.topic != topic {
            return Err("That push gateway receipt doesn't match the requested APNs topic.".into());
        }
    }
    if claims.exp <= claims.iat || claims.exp <= now_secs {
        return Err("That push gateway receipt has expired.".into());
    }
    Ok((trimmed.to_owned(), claims.topic, claims.exp))
}

/// Signs a `/v1/notify` request body using the exact `apex-push-notify-v1` message format
/// verified by `push.apexdeck.ai`.
pub(crate) fn sign_gateway_notify(
    keypair: &Ed25519KeyPair,
    timestamp_secs: u64,
    nonce: &str,
    raw_body: &[u8],
) -> String {
    let body_hash = hex_encode(&Sha256::digest(raw_body));
    let message = format!("apex-push-notify-v1\n{timestamp_secs}\n{nonce}\n{body_hash}");
    b64(keypair.sign(message.as_bytes()).as_ref())
}

fn random_nonce() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not generate a push request nonce.".to_string())?;
    Ok(b64(&bytes))
}

/// The ES256 token APNs wants, signed with the .p8 key.
fn token(config: &Apns, now_secs: u64) -> Result<String, String> {
    use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
    let pem = std::fs::read_to_string(&config.key_path).map_err(|e| format!("Could not read the APNs key: {e}"))?;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(body.trim()).map_err(|_| "The APNs key isn't valid PEM.".to_string())?;
    let rng = ring::rand::SystemRandom::new();
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng).map_err(|_| "The APNs key isn't a P-256 key.".to_string())?;
    let header = b64(json!({ "alg": "ES256", "kid": config.key_id }).to_string().as_bytes());
    let claims = b64(json!({ "iss": config.team_id, "iat": now_secs }).to_string().as_bytes());
    let input = format!("{header}.{claims}");
    let signature = key.sign(&rng, input.as_bytes()).map_err(|_| "Could not sign the APNs token.".to_string())?;
    Ok(format!("{input}.{}", b64(signature.as_ref())))
}

fn notice_payload(host_id: &str, assistant_id: &str, name: &str, body: &str) -> serde_json::Value {
    json!({ "aps": { "alert": { "title": name, "body": body }, "sound": "default" }, "hostId": host_id, "assistantId": assistant_id })
}

// Native categories are registered at launch. Only publish choices that can be shown
// in full on one notification and answered by selecting a single option.
fn add_question_actions(payload: &mut serde_json::Value, pending: &serde_json::Value) {
    let Some(questions) = pending["questions"].as_array() else { return };
    let [question] = questions.as_slice() else { return };
    let Ok(question) = serde_json::from_value::<apex_core::question::Question>(question.clone()) else { return };
    let readable = |text: &str, limit: usize| {
        !text.trim().is_empty() && text.chars().count() <= limit && !text.chars().any(char::is_control)
    };
    if question.multi_select || !(1..=3).contains(&question.options.len()) || !readable(&question.question, 160) {
        return;
    }
    let labels: Vec<_> = question.options.iter().map(|option| option.label.as_str()).collect();
    if labels.iter().enumerate().any(|(index, label)| !readable(label, 40) || labels[..index].contains(label)) {
        return;
    }
    let category = if labels == ["Restart now", "Tonight at 11 PM"] {
        "apex.question.restart".to_owned()
    } else {
        format!("apex.question.choices.{}", labels.len())
    };
    let mut body = question.question;
    for (index, label) in labels.iter().enumerate() {
        body.push_str(&format!("\n{}. {label}", index + 1));
    }
    let mut actionable = payload.clone();
    actionable["aps"]["category"] = json!(category);
    actionable["aps"]["alert"]["body"] = json!(body);
    actionable["choiceLabels"] = json!(labels);
    if actionable.to_string().len() <= 4096 {
        *payload = actionable;
    }
}

fn include_push_preview(privacy: &crate::personal::Privacy) -> bool {
    !privacy.local_only && privacy.push_previews
}

fn grouped_payloads(
    host: &str,
    assistant: &str,
    name: &str,
    include_preview: bool,
    notices: &[Notice],
    pending: impl Fn(&crate::personal_questions::WorkerQuestionNotice) -> Option<serde_json::Value>,
) -> Vec<serde_json::Value> {
    let mut payloads = Vec::new();
    let mut updates = Vec::new();
    // A thread's own request is texted only; Alfred adds no phone alert for it.
    for notice in notices.iter().filter(|notice| !notice.fingerprint.starts_with("thread-")) {
        if let Some(question) = &notice.question {
            let Some(live) = pending(question) else { continue };
            let is_remote = live.get("remote").and_then(|v| v.as_bool()) == Some(true);
            let body = if is_remote && include_preview {
                if let Some(place) = live
                    .get("machinePhrase")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    format!("A worker on {place} has a question for you. Open Deck on {place}.")
                } else if let Some(machine) = live
                    .get("machine")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    let place = crate::personal_remote::machine_phrase(machine);
                    format!("A worker on {place} has a question for you. Open Deck on {place}.")
                } else {
                    "A worker on another machine has a question for you. Open Deck there.".to_owned()
                }
            } else {
                "A worker has a question for you.".to_owned()
            };
            let mut payload = notice_payload(host, assistant, name, &body);
            payload["question"] = json!(question);
            payload["aps"]["category"] = json!("apex.question.open");
            if include_preview && !is_remote {
                add_question_actions(&mut payload, &live);
            }
            payloads.push(payload);
        } else {
            updates.push(notice.text.as_str());
        }
    }
    if !updates.is_empty() {
        let body: String = if !include_preview {
            "New update from your assistant.".into()
        } else if updates.len() == 1 {
            updates[0].chars().take(240).collect()
        } else {
            format!("{} updates: {}", updates.len(), updates.join(" · ")).chars().take(240).collect()
        };
        payloads.push(notice_payload(host, assistant, name, &body));
    }
    payloads
}

impl Host {
    /// Return this host's public push signing key and gateway configuration.
    pub fn personal_push_info(&self) -> Result<PushInfo, String> {
        let (_, host_key) = load_or_create_host_key(self.data_dir())?;
        Ok(PushInfo {
            host_key,
            gateway_url: gateway_url(),
            local_apns: self.data_dir().join("apns.json").exists(),
        })
    }

    /// Push delivered notices to every phone registered with their assistant.
    pub(crate) async fn personal_push(&self, notices: Vec<(String, Notice)>) {
        if notices.is_empty() {
            return;
        }
        // Batch ordinary updates per assistant. Each worker question has its own target.
        let mut by_assistant: BTreeMap<String, Vec<Notice>> = Default::default();
        for (id, notice) in notices {
            by_assistant.entry(id).or_default().push(notice);
        }
        let assistants = self.personal_list().unwrap_or_default();
        match std::fs::read_to_string(self.data_dir().join("apns.json")) {
            Ok(text) => self.send_direct_apns(&text, by_assistant, &assistants).await,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let base = gateway_url();
                self.send_via_gateway(by_assistant, &assistants, &base).await;
            }
            Err(error) => eprintln!("Personal assistant push: could not read apns.json: {error}"),
        }
    }

    async fn send_direct_apns(
        &self,
        text: &str,
        by_assistant: BTreeMap<String, Vec<Notice>>,
        assistants: &[crate::personal::PersonalAssistant],
    ) {
        let config: Apns = match serde_json::from_str(text) {
            Ok(config) => config,
            Err(error) => { eprintln!("Personal assistant push: apns.json is invalid: {error}"); return; }
        };
        if !supported_topic(&config.topic) {
            eprintln!("Personal assistant push: apns.json names an unsupported APNs topic");
            return;
        }
        let jwt = match token(&config, crate::personal::now() / 1000) {
            Ok(jwt) => jwt,
            Err(error) => { eprintln!("Personal assistant push: {error}"); return; }
        };
        let client = match reqwest::Client::builder().http2_prior_knowledge().timeout(std::time::Duration::from_secs(15)).build() {
            Ok(client) => client,
            Err(error) => { eprintln!("Personal assistant push: {error}"); return; }
        };

        for (id, notices) in by_assistant {
            let Some(assistant) = assistants.iter().find(|a| a.id == id) else { continue };
            let preview = include_push_preview(&assistant.privacy);
            let payloads = grouped_payloads(&assistant.host_id, &id, &assistant.name, preview, &notices,
                |target| self.pending_worker_question(&assistant.host_id, &id, target));
            for payload in payloads {
                for device in &assistant.push_devices {
                    let Some(topic) = device_topic(device, &config) else { continue };
                    let base = if config.sandbox {
                        "https://api.sandbox.push.apple.com"
                    } else {
                        "https://api.push.apple.com"
                    };
                    let sent = client.post(format!("{base}/3/device/{}", device.token))
                        .header("authorization", format!("bearer {jwt}"))
                        .header("apns-topic", topic)
                        .header("apns-push-type", "alert")
                        .json(&payload).send().await;
                    match sent {
                        Ok(response) if response.status().is_success() => {}
                        Ok(response) => eprintln!("Personal assistant push: APNs answered {}", response.status()),
                        Err(error) => eprintln!("Personal assistant push: {error}"),
                    }
                }
            }
        }
    }

    pub(crate) async fn send_via_gateway(
        &self,
        by_assistant: BTreeMap<String, Vec<Notice>>,
        assistants: &[crate::personal::PersonalAssistant],
        gateway_base: &str,
    ) {
        let has_receipt_device = by_assistant.keys().any(|id| {
            assistants
                .iter()
                .find(|a| a.id == *id)
                .is_some_and(|a| a.push_devices.iter().any(|d| d.receipt.is_some()))
        });
        if !has_receipt_device {
            return;
        }
        let (keypair, host_key) = match load_or_create_host_key(self.data_dir()) {
            Ok(loaded) => loaded,
            Err(error) => { eprintln!("Personal assistant push: {error}"); return; }
        };
        let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build() {
            Ok(client) => client,
            Err(error) => { eprintln!("Personal assistant push: {error}"); return; }
        };
        let endpoint = format!("{}/v1/notify", gateway_base.trim_end_matches('/'));

        for (id, notices) in by_assistant {
            let Some(assistant) = assistants.iter().find(|a| a.id == id) else { continue };
            if !assistant.push_devices.iter().any(|d| d.receipt.is_some()) {
                continue;
            }
            let preview = include_push_preview(&assistant.privacy);
            let payloads = grouped_payloads(&assistant.host_id, &id, &assistant.name, preview, &notices,
                |target| self.pending_worker_question(&assistant.host_id, &id, target));
            if payloads.is_empty() {
                continue;
            }

            let mut removed: Vec<(String, String)> = Vec::new();
            let mut cleared: Vec<(String, String)> = Vec::new();
            let mut skip_tokens: HashSet<String> = HashSet::new();

            for payload in payloads {
                for device in &assistant.push_devices {
                    let Some(receipt) = device.receipt.as_deref() else { continue };
                    if skip_tokens.contains(&device.token) {
                        continue;
                    }
                    let now_secs = crate::personal::now() / 1000;
                    if device.receipt_expires_at.is_some_and(|exp| exp <= now_secs) {
                        cleared.push((device.token.clone(), receipt.to_owned()));
                        skip_tokens.insert(device.token.clone());
                        continue;
                    }
                    let Ok(body_bytes) = serde_json::to_vec(&json!({ "receipt": receipt, "payload": payload })) else {
                        continue;
                    };
                    let Ok(nonce) = random_nonce() else { continue };
                    let signature = sign_gateway_notify(&keypair, now_secs, &nonce, &body_bytes);
                    let sent = client
                        .post(&endpoint)
                        .header("content-type", "application/json")
                        .header("x-apex-host-key", &host_key)
                        .header("x-apex-timestamp", now_secs.to_string())
                        .header("x-apex-nonce", &nonce)
                        .header("x-apex-signature", &signature)
                        .body(body_bytes)
                        .send()
                        .await;
                    match sent {
                        Ok(response) if response.status().is_success() => {}
                        Ok(response) if response.status().as_u16() == 410 => {
                            eprintln!("Personal assistant push: gateway reported unregistered device (410); pruning");
                            removed.push((device.token.clone(), receipt.to_owned()));
                            skip_tokens.insert(device.token.clone());
                        }
                        Ok(response) if response.status().as_u16() == 403 => {
                            eprintln!("Personal assistant push: gateway rejected receipt (403); clearing for refresh");
                            cleared.push((device.token.clone(), receipt.to_owned()));
                            skip_tokens.insert(device.token.clone());
                        }
                        Ok(response) => eprintln!("Personal assistant push: gateway answered {}", response.status()),
                        Err(error) => eprintln!("Personal assistant push: gateway request failed: {error}"),
                    }
                }
            }

            if !removed.is_empty() || !cleared.is_empty() {
                let _ = self.change_assistant(&id, |saved| {
                    // Only remove or clear a device if its saved receipt still matches the
                    // failed attempt, so a concurrent fresh registration from the phone survives.
                    saved.push_devices.retain(|d| {
                        !removed.iter().any(|(tok, rcpt)| {
                            d.token.eq_ignore_ascii_case(tok) && d.receipt.as_deref() == Some(rcpt.as_str())
                        })
                    });
                    for d in &mut saved.push_devices {
                        if cleared.iter().any(|(tok, rcpt)| {
                            d.token.eq_ignore_ascii_case(tok) && d.receipt.as_deref() == Some(rcpt.as_str())
                        }) {
                            d.receipt = None;
                            d.receipt_expires_at = None;
                        }
                    }
                    Ok(())
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_payload_routes_same_assistant_id_to_its_durable_host() {
        let payload = super::notice_payload("alpha", "asst-1", "Helper", "Update");
        assert_eq!(payload["hostId"], "alpha");
        assert_eq!(payload["assistantId"], "asst-1");
        assert_eq!(payload["aps"]["alert"]["body"], "Update");
        let other = super::notice_payload("beta", "asst-1", "Helper", "Update");
        assert_ne!(payload["hostId"], other["hostId"]);
    }

    #[test]
    fn worker_questions_have_their_own_alerts_with_exact_targets() {
        fn notice(request: &str) -> crate::personal::Notice {
            let target = crate::personal_questions::WorkerQuestionNotice {
                host_id: "workers".into(), room_id: "room".into(), task_id: "task".into(),
                run_id: "run".into(), request: request.into(),
            };
            serde_json::from_value(serde_json::json!({
                "id": request, "text": "Private question", "urgent": true,
                "at": 1, "deliverAt": 1, "fingerprint": request, "question": target,
            })).unwrap()
        }
        let notices = vec![notice("one"), notice("two"), notice("already-answered")];
        let live = serde_json::json!({"questions": [{"question":"Choose a time", "options":[{"label":"Restart now"},{"label":"Tonight at 11 PM"}]}]});
        let pending = |target: &crate::personal_questions::WorkerQuestionNotice| (target.request != "already-answered").then(|| live.clone());
        let payloads = super::grouped_payloads("assistant-host", "alfred", "Alfred", false, &notices, pending);
        assert_eq!(payloads.len(), 2);
        assert_eq!(payloads[0]["question"]["request"], "one");
        assert_eq!(payloads[1]["question"]["request"], "two");
        assert_eq!(payloads[0]["question"]["hostId"], "workers");
        assert_eq!(payloads[0]["hostId"], "assistant-host");
        assert!(!payloads[0].to_string().contains("Private question"));
        assert!(!payloads[0].to_string().contains("Restart now"));
        assert_eq!(payloads[0]["aps"]["category"], "apex.question.open");
        let actionable = super::grouped_payloads("assistant-host", "alfred", "Alfred", true, &notices, pending);
        assert_eq!(actionable.len(), 2);
        assert_eq!(actionable[0]["aps"]["category"], "apex.question.restart");
        assert_eq!(actionable[0]["choiceLabels"], serde_json::json!(["Restart now", "Tonight at 11 PM"]));
    }

    #[test]
    fn numbered_buttons_match_the_labels_shown_and_complex_questions_open_in_chat() {
        use serde_json::json;
        let question = json!({"question": "Which database?", "options": [{"label":"SQLite"}, {"label":"Postgres"}]});
        let mut alert = json!({"aps":{"category":"apex.question.open","alert":{}}});
        let original = alert.clone();
        super::add_question_actions(&mut alert, &json!({"questions":[question]}));
        assert_eq!(alert["aps"]["category"], "apex.question.choices.2");
        assert_eq!(alert["aps"]["alert"]["body"], "Which database?\n1. SQLite\n2. Postgres");
        assert_eq!(alert["choiceLabels"], json!(["SQLite", "Postgres"]));
        let mut multi = question.clone();
        multi["multi_select"] = json!(true);
        for unsupported in [json!([multi]), json!([question, question]), json!([]),
            json!([{"question":"Choose", "options":[{"label":"X"},{"label":"X"}]}])] {
            let mut alert = original.clone();
            super::add_question_actions(&mut alert, &json!({"questions": unsupported}));
            assert_eq!(alert, original);
        }
    }

    #[test]
    fn apns_topic_defaults_to_active_channel_and_honors_per_device_topic() {
        let config: super::Apns = serde_json::from_str(
            r#"{"keyPath":"/tmp/key.p8","keyId":"ABC","teamId":"TEAM123"}"#
        ).unwrap();
        assert_eq!(config.topic, apex_provenance::channel::IOS_ID);
        let dev = |token: String, topic: Option<&str>| crate::personal::PushDevice {
            token, added_at: 1, topic: topic.map(str::to_owned), receipt: None, receipt_expires_at: None,
        };
        let legacy = dev("a".repeat(64), None);
        let stable = dev("b".repeat(64), Some("dev.apexdeck.phone"));
        let nightly = dev("c".repeat(64), Some("dev.apexdeck.phone.nightly"));
        let unknown = dev("d".repeat(64), Some("com.example.rogue"));
        assert_eq!(super::device_topic(&legacy, &config), Some(apex_provenance::channel::IOS_ID));
        assert_eq!(super::device_topic(&stable, &config), Some("dev.apexdeck.phone"));
        assert_eq!(super::device_topic(&nightly, &config), Some("dev.apexdeck.phone.nightly"));
        assert_eq!(super::device_topic(&unknown, &config), None);
        let vpstest = dev("e".repeat(64), Some("dev.apexdeck.phone.vpstest"));
        assert_eq!(super::device_topic(&vpstest, &config), None);
        assert!(!super::supported_topic("dev.apexdeck.phone.vpstest"));
    }

    // Remove `&& !is_remote` or the `is_remote && include_preview` body branch in `grouped_payloads` in push.rs to make this fail.
    #[test]
    fn remote_worker_question_has_no_quick_answers_and_names_machine() {
        let target = crate::personal_questions::WorkerQuestionNotice {
            host_id: "pc".into(), room_id: "room-1".into(), task_id: "job-1".into(),
            run_id: "run-1".into(), request: "req-1".into(),
        };
        let notice: crate::personal::Notice = serde_json::from_value(serde_json::json!({
            "id": "n-1", "text": "A worker in apex-deck on your PC has a question for you.", "urgent": true,
            "at": 1, "deliverAt": 1, "fingerprint": "remote-question:job-1:r1", "question": target,
        })).unwrap();
        // Even if questions were attached, a remote worker question must never emit quick-answer buttons.
        let remote_live = serde_json::json!({
            "remote": true,
            "hostId": "pc",
            "machine": "PC",
            "machinePhrase": "your PC",
            "questions": [{"question": "Deploy?", "options": [{"label": "Yes"}, {"label": "No"}]}],
        });
        let payloads = super::grouped_payloads("vps", "alfred", "Alfred", true, &[notice.clone()], |_| Some(remote_live.clone()));
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0]["aps"]["category"], "apex.question.open");
        assert!(payloads[0].get("choiceLabels").is_none());
        let body = payloads[0]["aps"]["alert"]["body"].as_str().unwrap();
        assert!(body.contains("your PC") && body.contains("Open Deck on your PC"), "{body}");

        let private_payloads = super::grouped_payloads("vps", "alfred", "Alfred", false, &[notice], |_| Some(remote_live.clone()));
        assert_eq!(private_payloads[0]["aps"]["category"], "apex.question.open");
        assert!(private_payloads[0].get("choiceLabels").is_none());
        assert_eq!(private_payloads[0]["aps"]["alert"]["body"], "A worker has a question for you.");
    }

    #[test]
    fn push_host_key_is_created_0600_persisted_and_never_overwritten_when_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let (_, first) = load_or_create_host_key(dir.path()).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(PUSH_HOST_KEY_FILE)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let (_, second) = load_or_create_host_key(dir.path()).unwrap();
        assert_eq!(first, second);

        std::fs::write(dir.path().join(PUSH_HOST_KEY_FILE), "not-valid-hex\n").unwrap();
        assert!(load_or_create_host_key(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join(PUSH_HOST_KEY_FILE)).unwrap(), "not-valid-hex\n");
    }

    #[test]
    fn validated_gateway_url_allows_only_official_https_or_loopback_http() {
        assert_eq!(validated_gateway_url("https://push.apexdeck.ai"), Some("https://push.apexdeck.ai".into()));
        assert_eq!(validated_gateway_url("https://push.apexdeck.ai/"), Some("https://push.apexdeck.ai".into()));
        assert_eq!(validated_gateway_url("http://127.0.0.1:8787"), Some("http://127.0.0.1:8787".into()));
        assert_eq!(validated_gateway_url("http://[::1]:8787/"), Some("http://[::1]:8787".into()));
        assert_eq!(validated_gateway_url("http://localhost:9000"), Some("http://localhost:9000".into()));
        for rejected in [
            "http://push.apexdeck.ai",
            "https://evil.example",
            "https://push.apexdeck.ai/v1/notify",
            "https://user:pass@push.apexdeck.ai",
            "http://127.0.0.1:8787/extra",
            "http://127.0.0.1:8787?x=1",
            "http://127.0.0.1",
            "http://192.168.1.5:8787",
        ] {
            assert_eq!(validated_gateway_url(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn include_push_preview_is_opaque_by_default_and_local_only_overrides_previews() {
        let default = crate::personal::Privacy::default();
        assert!(!default.local_only);
        assert!(!default.push_previews);
        assert!(!include_push_preview(&default));
        assert!(include_push_preview(&crate::personal::Privacy {
            local_only: false,
            allowed_endpoints: vec![],
            push_previews: true,
        }));
        assert!(!include_push_preview(&crate::personal::Privacy {
            local_only: true,
            allowed_endpoints: vec![],
            push_previews: true,
        }));
    }

    #[tokio::test]
    async fn gateway_delivery_signs_requests_respects_preview_toggle_and_handles_403_and_410() {
        use std::sync::{Arc, Mutex as StdMutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        #[derive(Clone, Debug)]
        struct Captured {
            headers: BTreeMap<String, String>,
            body: Vec<u8>,
        }

        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("host-id"), "mac-1").unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let host = Host::new(crate::HostPaths { data: data.clone(), downloads: None }, tokio::runtime::Handle::current());
        let profile = json!({"id":"p","display_name":"W","backend":{"kind":"open_ai_compatible","base_url":"http://127.0.0.1:9/v1","model":"m","api_key_env":null},"effort":null,"access":"ask"});
        let assistant = host.personal_create(serde_json::from_value(json!({
            "name": "Alfred", "style": "", "folder": project, "profile": profile
        })).unwrap()).unwrap();

        let info = host.personal_push_info().unwrap();
        let now_secs = crate::personal::now() / 1000;
        let exp = now_secs + 86_400;
        let make_receipt = |tok: &str| {
            let payload = serde_json::to_vec(&json!({
                "v": 1, "hostKey": info.host_key, "token": tok,
                "topic": "dev.apexdeck.phone.nightly", "sandbox": false,
                "iat": now_secs, "exp": exp
            })).unwrap();
            format!("v1.{}.{}", b64(&payload), b64(&[9u8; 64]))
        };

        let ok_tok = "1".repeat(64);
        let expired_on_gw_tok = "2".repeat(64);
        let dead_tok = "3".repeat(64);
        let ok_rcpt = make_receipt(&ok_tok);
        let rej_rcpt = make_receipt(&expired_on_gw_tok);
        let dead_rcpt = make_receipt(&dead_tok);

        host.personal_push_register(&assistant.id, &ok_tok, Some("dev.apexdeck.phone.nightly"), Some(&ok_rcpt)).unwrap();
        host.personal_push_register(&assistant.id, &expired_on_gw_tok, Some("dev.apexdeck.phone.nightly"), Some(&rej_rcpt)).unwrap();
        host.personal_push_register(&assistant.id, &dead_tok, Some("dev.apexdeck.phone.nightly"), Some(&dead_rcpt)).unwrap();

        let captured: Arc<StdMutex<Vec<Captured>>> = Arc::new(StdMutex::new(Vec::new()));
        let captured_srv = Arc::clone(&captured);
        let statuses = Arc::new(StdMutex::new(std::collections::VecDeque::from([200u16, 403u16, 410u16, 200u16])));
        let statuses_srv = Arc::clone(&statuses);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 { break; }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head = String::from_utf8_lossy(&raw[..pos]);
                            for line in head.lines().skip(1) {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if raw.len() >= end + content_len { break; }
                    }
                }
                let end = header_end.unwrap_or(raw.len());
                let head = String::from_utf8_lossy(&raw[..end]);
                let mut headers = BTreeMap::new();
                for line in head.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                let body = raw[end..raw.len().min(end + content_len)].to_vec();
                captured_srv.lock().unwrap().push(Captured { headers, body });
                let status = statuses_srv.lock().unwrap().pop_front().unwrap_or(200);
                let resp_body = match status {
                    200 => r#"{"ok":true,"status":200}"#,
                    403 => r#"{"ok":false,"error":"Invalid or expired push receipt"}"#,
                    410 => r#"{"ok":false,"status":410,"reason":"Unregistered"}"#,
                    _ => r#"{"ok":false}"#,
                };
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let secret_notice: Notice = serde_json::from_value(json!({
            "id": "pn-1", "text": "Sensitive deployment secret", "urgent": true,
            "at": 1000, "deliverAt": 1000, "fingerprint": "fp-1"
        })).unwrap();

        // Pass 1: default privacy (local_only=false, push_previews=false) -> opaque alert!
        let mut batch = BTreeMap::new();
        batch.insert(assistant.id.clone(), vec![secret_notice.clone()]);
        let list = host.personal_list().unwrap();
        host.send_via_gateway(batch, &list, &base_url).await;

        {
            let reqs = captured.lock().unwrap();
            assert_eq!(reqs.len(), 3);
            for req in reqs.iter() {
                assert_eq!(req.headers.get("x-apex-host-key").map(String::as_str), Some(info.host_key.as_str()));
                let ts = req.headers.get("x-apex-timestamp").unwrap();
                let nonce = req.headers.get("x-apex-nonce").unwrap();
                let sig_b64 = req.headers.get("x-apex-signature").unwrap();
                let sig = decode_canonical_b64url(sig_b64).unwrap();
                let pub_bytes = hex_decode_32(&info.host_key).unwrap();
                let body_hash = hex_encode(&Sha256::digest(&req.body));
                let msg = format!("apex-push-notify-v1\n{ts}\n{nonce}\n{body_hash}");
                ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &pub_bytes)
                    .verify(msg.as_bytes(), &sig)
                    .expect("host Ed25519 signature must verify");
                let parsed: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(parsed["payload"]["aps"]["alert"]["body"], "New update from your assistant.");
                assert!(!String::from_utf8_lossy(&req.body).contains("Sensitive deployment secret"));
            }
        }

        // Check 403 cleared receipt (keeping device token) and 410 pruned dead device token.
        let after = host.personal_get(&assistant.id).unwrap();
        assert_eq!(after.push_devices.len(), 2);
        let d_ok = after.push_devices.iter().find(|d| d.token == ok_tok).unwrap();
        assert_eq!(d_ok.receipt.as_deref(), Some(ok_rcpt.as_str()));
        let d_rej = after.push_devices.iter().find(|d| d.token == expired_on_gw_tok).unwrap();
        assert_eq!(d_rej.receipt, None);
        assert_eq!(d_rej.receipt_expires_at, None);
        assert!(!after.push_devices.iter().any(|d| d.token == dead_tok));

        // Pass 2: opt into pushPreviews=true (with localOnly still false) -> sends update text to remaining device!
        host.personal_configure(&assistant.id, serde_json::from_value(json!({
            "privacy": { "localOnly": false, "allowedEndpoints": [], "pushPreviews": true }
        })).unwrap()).unwrap();
        let mut batch2 = BTreeMap::new();
        batch2.insert(assistant.id.clone(), vec![secret_notice]);
        let list2 = host.personal_list().unwrap();
        host.send_via_gateway(batch2, &list2, &base_url).await;

        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 4);
        let parsed: serde_json::Value = serde_json::from_slice(&reqs[3].body).unwrap();
        assert_eq!(parsed["payload"]["aps"]["alert"]["body"], "Sensitive deployment secret");
    }

    #[test]
    fn host_notify_signature_matches_apex_cloud_webcrypto_ed25519_vector() {
        // Cross-checked directly against apex-cloud workers/push/src/crypto.ts
        // verifyHostRequestSignature (WebCrypto Ed25519 + SHA-256).
        let seed = [0x11u8; 32];
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        assert_eq!(
            hex_encode(pair.public_key().as_ref()),
            "d04ab232742bb4ab3a1368bd4615e4e6d0224ab71a016baf8520a332c9778737"
        );
        let body = br#"{"receipt":"v1.test","payload":{"aps":{}}}"#;
        let sig = sign_gateway_notify(&pair, 1_766_890_000, "abcdefghijklmnop", body);
        assert_eq!(
            sig,
            "X2PxyQiva5TefHaSVCuvXCs_tfSuPZWBXbgm1Wl6VZBS7Y5GOrNJL5qawVqFtlyGfyEb-sI-88Re-6vhm-9sDg"
        );
    }
}
