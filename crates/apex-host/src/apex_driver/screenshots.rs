//! A screenshot grant covers one tested provider, route and model. Text-only
//! qualification, a model name on a relay, and Full Access never imply it.
use super::decision::{
    profile_id, Decision, DecisionConfig, DecisionError, DecisionRequest, Route, ADAPTER_VERSION,
    SCHEMA_VERSION,
};
use apex_adapters::live_decision::decide_with;
use apex_adapters::live_decision::{ChatCompletionsCodec, DecisionCodec, Prompt, Transport};
use apex_core::computer_live::{decode_proposal, Target, Verb};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::rand::{SecureRandom, SystemRandom};
use std::path::PathBuf;
use tokio::sync::watch;

pub(super) const FLAG: &str = "venice_screenshots";
const KEY: &str = "VENICE_API_KEY";
const ORIGIN: &str = "https://api.venice.ai";
const BASE: &str = "https://api.venice.ai/api/v1";
const MODEL: &str = "deepseek-v4-1-flash-1214";
// Bump the first component if the approved destination or image test changes.
pub(super) const VERSION: [u32; 3] = [1, ADAPTER_VERSION, SCHEMA_VERSION];

pub(super) fn profile() -> String {
    profile_id(KEY, ORIGIN, "chat_completions", MODEL)
}

pub(super) fn eligible(config: &DecisionConfig) -> bool {
    config.route == Route::ChatCompletions
        && config.key_name.as_deref() == Some(KEY)
        && config.base_url == BASE
        && config.model == MODEL
}

/// Subscribe before key lookup. Recheck the ledger after lookup and cancel a
/// pending HTTP request on revocation, even if the switch is turned back on.
#[derive(Clone)]
pub(super) struct Gate {
    data: PathBuf,
    revoked: watch::Sender<()>,
}

impl Gate {
    pub(super) fn new(data: PathBuf) -> Self {
        Self {
            data,
            revoked: watch::channel(()).0,
        }
    }

    pub(super) fn revoke(&self) {
        self.revoked.send_replace(());
    }

    async fn authorized<T>(
        &self,
        mut revoked: watch::Receiver<()>,
        work: impl std::future::Future<Output = Result<T, DecisionError>>,
    ) -> Result<T, DecisionError> {
        if !super::capabilities::current(&self.data).venice_screenshots {
            return Err(DecisionError::Cancelled);
        }
        tokio::select! {
            biased;
            _ = revoked.changed() => Err(DecisionError::Cancelled),
            result = work => result,
        }
    }

    pub(super) async fn decide(
        &self,
        config: &DecisionConfig,
        request: DecisionRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<Decision, DecisionError> {
        if !eligible(config) {
            return Err(DecisionError::Cancelled);
        }
        let revoked = self.revoked.subscribe();
        let key = tokio::task::spawn_blocking(|| apex_adapters::keys::lookup(KEY))
            .await
            .ok()
            .flatten()
            .ok_or(DecisionError::NoKey)?;
        let transport = super::qualify::QualTransport::new();
        self.authorized(
            revoked,
            decide_with(
                &ChatCompletionsCodec,
                &transport,
                config,
                request,
                cancel,
                Some(key),
            ),
        )
        .await
    }
}

// A synthetic image only. No live window or cursor is involved in this check.
// The answer is in the JPEG, never in the text or the order of the choices.
fn challenge(cell: u8) -> Option<Prompt> {
    let image = image::RgbImage::from_fn(480, 480, |x, y| {
        let index = (y / 120) * 4 + x / 120;
        image::Rgb(if x % 120 < 4 || y % 120 < 4 {
            [255, 255, 255]
        } else if index == u32::from(cell) {
            [0, 80, 255]
        } else {
            [205, 205, 205]
        })
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode_image(&image)
        .ok()?;
    Some(Prompt {
        system: "Identify the blue square in this synthetic image. Call propose exactly once.".into(),
        user_text: "View 1. The four rows of the grid have these refs from left to right:\ne1 e2 e3 e4\ne5 e6 e7 e8\ne9 e10 e11 e12\ne13 e14 e15 e16\nUse verb point with view 1 and the ref of the only blue square.".into(),
        image: Some(("image/jpeg".into(), STANDARD.encode(bytes))),
    })
}

fn passed(cell: u8, body: &[u8]) -> bool {
    let Ok((args, _)) = ChatCompletionsCodec.parse(body) else {
        return false;
    };
    let Ok(proposal) = decode_proposal(&args) else {
        return false;
    };
    proposal.view == 1
        && matches!(proposal.verb, Verb::Point { target: Target::Ref(r) }
        if r == format!("e{}", cell + 1))
}

pub(super) async fn probe(transport: &dyn Transport) -> bool {
    let mut seed = [0u8];
    if SystemRandom::new().fill(&mut seed).is_err() {
        return false;
    }
    let cell = seed[0] % 16;
    let Some(prompt) = challenge(cell) else {
        return false;
    };
    let Some(key) = apex_adapters::keys::lookup(KEY) else {
        return false;
    };
    let url = format!("{BASE}/{}", ChatCompletionsCodec.path());
    let body = ChatCompletionsCodec.build(MODEL, &prompt);
    matches!(transport.post(&url, Some(&key), &body).await,
        Ok((200..=299, bytes)) if passed(cell, &bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn revoke_during_lookup_or_network_wait_cancels_the_image_request() {
        let dir = tempfile::tempdir().unwrap();
        let gate = Gate::new(dir.path().to_path_buf());
        let stale = gate.revoked.subscribe();
        gate.revoke();
        assert!(super::super::capabilities::set(dir.path(), "decide", true));
        assert!(super::super::capabilities::set(dir.path(), FLAG, true));
        let never = async {
            panic!("revoked request reached the network");
            #[allow(unreachable_code)]
            Ok(())
        };
        assert_eq!(
            gate.authorized(stale, never).await,
            Err(DecisionError::Cancelled)
        );
        let pending = async {
            gate.revoke();
            std::future::pending::<Result<(), DecisionError>>().await
        };
        assert_eq!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                gate.authorized(gate.revoked.subscribe(), pending)
            )
            .await
            .unwrap(),
            Err(DecisionError::Cancelled)
        );
    }

    #[test]
    fn only_the_exact_venice_route_can_receive_images() {
        let valid = DecisionConfig {
            route: Route::ChatCompletions,
            model: MODEL.into(),
            key_name: Some(KEY.into()),
            base_url: BASE.into(),
        };
        assert!(eligible(&valid));
        for bad in [
            DecisionConfig {
                base_url: format!("{BASE}/relay"),
                ..valid.clone()
            },
            DecisionConfig {
                base_url: "https://relay.invalid".into(),
                ..valid.clone()
            },
            DecisionConfig {
                key_name: None,
                ..valid.clone()
            },
            DecisionConfig {
                model: "other".into(),
                ..valid.clone()
            },
            DecisionConfig {
                route: Route::Responses,
                ..valid.clone()
            },
        ] {
            assert!(!eligible(&bad));
        }
    }

    #[test]
    fn only_pixels_reveal_the_answer_and_the_reply_must_point_to_it() {
        let a = challenge(0).unwrap();
        let b = challenge(15).unwrap();
        assert_eq!(a.user_text, b.user_text);
        assert_ne!(a.image, b.image);
        let image = image::load_from_memory(&STANDARD.decode(b.image.unwrap().1).unwrap())
            .unwrap()
            .to_rgb8();
        assert!(image.get_pixel(420, 420)[0] < 20);
        assert!(image.get_pixel(60, 60)[0] > 180);
        let reply = |verb: &str, view: u64| {
            serde_json::to_vec(&json!({"choices":[{"finish_reason":"tool_calls",
            "message":{"tool_calls":[{"type":"function","function":{"name":"propose",
            "arguments":json!({"verb":verb,"view":view,"ref":"e16"}).to_string()}}]}}]}))
            .unwrap()
        };
        assert!(passed(15, &reply("point", 1)));
        assert!(!passed(0, &reply("point", 1)));
        assert!(!passed(15, &reply("click", 1)));
        assert!(!passed(15, &reply("point", 2)));
        assert!(!passed(15, b"{}"));
    }
}
