//! Delivering notices to the iPhone with Apple's push service (APNs). Off
//! until `<data>/apns.json` names an APNs key on this machine:
//! `{"keyPath": "/path/AuthKey_ABC123.p8", "keyId": "ABC123", "teamId": "TEAM123",
//!   "topic": "dev.apexdeck.phone", "sandbox": true}`.
//! The phone registers its device token with `personal_push_register`.
//! Question alerts include their prompt and choices only when the assistant allows
//! sending text through APNs. Local-only assistants send an opaque question reference.

use serde::Deserialize;
use serde_json::json;

use crate::personal::Notice;
use crate::Host;

fn default_topic() -> String {
    apex_provenance::channel::IOS_ID.to_owned()
}

fn supported_topic(topic: &str) -> bool {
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

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The ES256 token APNs wants, signed with the .p8 key.
fn token(config: &Apns, now_secs: u64) -> Result<String, String> {
    use base64::Engine;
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

fn grouped_payloads(host: &str, assistant: &str, name: &str, local_only: bool, notices: &[Notice],
    pending: impl Fn(&crate::personal_questions::WorkerQuestionNotice) -> Option<serde_json::Value>,
) -> Vec<serde_json::Value> {
    let mut payloads = Vec::new();
    let mut updates = Vec::new();
    // A thread's own request is texted only; Alfred adds no phone alert for it.
    for notice in notices.iter().filter(|notice| !notice.fingerprint.starts_with("thread-")) {
        if let Some(question) = &notice.question {
            let Some(live) = pending(question) else { continue };
            let is_remote = live.get("remote").and_then(|v| v.as_bool()) == Some(true);
            let body = if is_remote && !local_only {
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
            if !local_only && !is_remote {
                add_question_actions(&mut payload, &live);
            }
            payloads.push(payload);
        } else {
            updates.push(notice.text.as_str());
        }
    }
    if !updates.is_empty() {
        let body: String = if local_only {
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
    /// Push delivered notices to every phone registered with their assistant.
    pub(crate) async fn personal_push(&self, notices: Vec<(String, Notice)>) {
        let Ok(text) = std::fs::read_to_string(self.data_dir().join("apns.json")) else { return };
        let config: Apns = match serde_json::from_str(&text) {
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

        let assistants = self.personal_list().unwrap_or_default();
        // Batch ordinary updates per assistant. Each worker question has its own target.
        let mut by_assistant: std::collections::BTreeMap<String, Vec<Notice>> = Default::default();
        for (id, notice) in notices {
            by_assistant.entry(id).or_default().push(notice);
        }
        for (id, notices) in by_assistant {
            let Some(assistant) = assistants.iter().find(|a| a.id == id) else { continue };
            let payloads = grouped_payloads(&assistant.host_id, &id, &assistant.name, assistant.privacy.local_only, &notices,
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
}

#[cfg(test)]
mod tests {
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
        let payloads = super::grouped_payloads("assistant-host", "alfred", "Alfred", true, &notices, pending);
        assert_eq!(payloads.len(), 2);
        assert_eq!(payloads[0]["question"]["request"], "one");
        assert_eq!(payloads[1]["question"]["request"], "two");
        assert_eq!(payloads[0]["question"]["hostId"], "workers");
        assert_eq!(payloads[0]["hostId"], "assistant-host");
        assert!(!payloads[0].to_string().contains("Private question"));
        assert!(!payloads[0].to_string().contains("Restart now"));
        assert_eq!(payloads[0]["aps"]["category"], "apex.question.open");
        let actionable = super::grouped_payloads("assistant-host", "alfred", "Alfred", false, &notices, pending);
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
        let legacy = crate::personal::PushDevice { token: "a".repeat(64), added_at: 1, topic: None };
        let stable = crate::personal::PushDevice { token: "b".repeat(64), added_at: 2, topic: Some("dev.apexdeck.phone".into()) };
        let nightly = crate::personal::PushDevice { token: "c".repeat(64), added_at: 3, topic: Some("dev.apexdeck.phone.nightly".into()) };
        let unknown = crate::personal::PushDevice { token: "d".repeat(64), added_at: 4, topic: Some("com.example.rogue".into()) };
        assert_eq!(super::device_topic(&legacy, &config), Some(apex_provenance::channel::IOS_ID));
        assert_eq!(super::device_topic(&stable, &config), Some("dev.apexdeck.phone"));
        assert_eq!(super::device_topic(&nightly, &config), Some("dev.apexdeck.phone.nightly"));
        assert_eq!(super::device_topic(&unknown, &config), None);
        let vpstest = crate::personal::PushDevice { token: "e".repeat(64), added_at: 5, topic: Some("dev.apexdeck.phone.vpstest".into()) };
        assert_eq!(super::device_topic(&vpstest, &config), None);
        assert!(!super::supported_topic("dev.apexdeck.phone.vpstest"));
    }

    // Remove `&& !is_remote` or the `is_remote && !local_only` body branch in `grouped_payloads` in push.rs to make this fail.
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
        let payloads = super::grouped_payloads("vps", "alfred", "Alfred", false, &[notice.clone()], |_| Some(remote_live.clone()));
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0]["aps"]["category"], "apex.question.open");
        assert!(payloads[0].get("choiceLabels").is_none());
        let body = payloads[0]["aps"]["alert"]["body"].as_str().unwrap();
        assert!(body.contains("your PC") && body.contains("Open Deck on your PC"), "{body}");

        let private_payloads = super::grouped_payloads("vps", "alfred", "Alfred", true, &[notice], |_| Some(remote_live.clone()));
        assert_eq!(private_payloads[0]["aps"]["category"], "apex.question.open");
        assert!(private_payloads[0].get("choiceLabels").is_none());
        assert_eq!(private_payloads[0]["aps"]["alert"]["body"], "A worker has a question for you.");
    }
}
