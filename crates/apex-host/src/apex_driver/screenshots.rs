//! Screenshots for the model are decided automatically, per model.
//!
//! A profile may receive a window screenshot only when its qualification record says `vision`:
//! the model passed a synthetic click-by-pixel test (below) in the same transport, codec and
//! configuration it is qualified with. There is no switch to flip and no list of models.
//!
//! `Gate` wraps every model request so that switching decisions off (or the driver off, or
//! Emergency Cutoff) cancels a request already on the wire, and an image request is never sent
//! unless the profile's record still says `vision`.
use super::decision::{
    load_records, profile_id, resolve_profile, Decision, DecisionConfig, DecisionError, DecisionRequest,
    Route,
};
use apex_adapters::live_decision::{decode_proposal, fetch, DecisionCodec, Transport};
use apex_core::computer_live::{Observation, ObservationImage, Verb};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::rand::{SecureRandom, SystemRandom};
use std::path::PathBuf;
use tokio::sync::watch;

/// Size of the synthetic screenshot, the target square, and how far outside it still counts.
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const SQUARE: u32 = 32;
const MARGIN: u32 = 4;
/// Every trial must land inside the square.
pub(super) const TRIALS: usize = 3;

/// Subscribe before the request starts, so a revocation can't slip between the check and the
/// network wait: it cancels a pending HTTP request even if decisions are turned back on.
#[derive(Clone)]
pub(super) struct Gate {
    data: PathBuf,
    revoked: watch::Sender<()>,
}

impl Gate {
    pub(super) fn new(data: PathBuf) -> Self {
        Self { data, revoked: watch::channel(()).0 }
    }

    pub(super) fn revoke(&self) {
        self.revoked.send_replace(());
    }

    /// An image request needs the profile's record to still say `vision`.
    fn vision_recorded(&self, config: &DecisionConfig) -> bool {
        let records = load_records(&self.data.join("driver-qualifications.json"));
        let route = match config.route {
            Route::ChatCompletions => "chat_completions",
            Route::Responses => "responses",
            Route::Subscription => "subscription",
        };
        let Some(origin) = apex_adapters::live_qualify::origin_of(&config.base_url) else { return false };
        let id = profile_id(config.key_name.as_deref().unwrap_or(""), &origin, route, &config.model);
        resolve_profile(&records, &id).is_some_and(|(_, _, vision)| vision)
    }

    async fn authorized<T>(
        &self,
        mut revoked: watch::Receiver<()>,
        // `Some` for an image request: the profile it is for.
        image_for: Option<&DecisionConfig>,
        work: impl std::future::Future<Output = Result<T, DecisionError>>,
    ) -> Result<T, DecisionError> {
        if !super::capabilities::current(&self.data).decide {
            return Err(DecisionError::Cancelled);
        }
        if image_for.is_some_and(|config| !self.vision_recorded(config)) {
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
        login_path: Option<String>,
    ) -> Result<Decision, DecisionError> {
        let revoked = self.revoked.subscribe();
        let image_for = request.allow_image.then_some(config);
        let work = apex_adapters::live_decision::decide_with_path(config, request, cancel, login_path);
        self.authorized(revoked, image_for, work).await
    }
}

// ---- the vision test ---------------------------------------------------------------

/// A synthetic 1280x800 image only: no live window, cursor or text is involved. The answer is in
/// the pixels, never in the words or in a ref.
fn challenge(x: u32, y: u32) -> Option<DecisionRequest> {
    let image = image::RgbImage::from_fn(WIDTH, HEIGHT, |px, py| {
        if (x..x + SQUARE).contains(&px) && (y..y + SQUARE).contains(&py) {
            image::Rgb([0, 80, 255])
        } else if px % 160 == 0 || py % 160 == 0 {
            image::Rgb([255, 255, 255])
        } else {
            image::Rgb([205, 205, 205])
        }
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&image).ok()?;
    Some(DecisionRequest {
        goal: "Click the middle of the only blue square in the screenshot".into(),
        intent_revision: 1,
        last_receipt: None,
        observation: Observation {
            view: 1,
            scene: 1,
            app: "Synthetic".into(),
            window_title: "Synthetic".into(),
            image_size: [WIDTH, HEIGHT],
            elements: Vec::new(),
            image: Some(ObservationImage { format: "jpeg".into(), base64: STANDARD.encode(bytes) }),
            withheld: None,
        },
        allow_image: true,
    })
}

/// The reply must be a `click` with `at` inside the square (a few pixels of slack) on view 1.
fn lands(x: u32, y: u32, args: &[u8]) -> bool {
    let Ok(proposal) = decode_proposal(args) else { return false };
    let Verb::ClickAt { at } = proposal.verb else { return false };
    proposal.view == 1
        && at[0] + MARGIN >= x
        && at[0] < x + SQUARE + MARGIN
        && at[1] + MARGIN >= y
        && at[1] < y + SQUARE + MARGIN
}

fn random_spot() -> Option<(u32, u32)> {
    let mut bytes = [0u8; 8];
    SystemRandom::new().fill(&mut bytes).ok()?;
    let x = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % (WIDTH - SQUARE);
    let y = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) % (HEIGHT - SQUARE);
    Some((x, y))
}

/// Three random squares, all must be clicked. Any failure, an HTTP error included, is simply
/// "no vision": it never fails the text qualification. Only a cancel is an `Err`.
pub(super) async fn vision_test(
    codec: &dyn DecisionCodec,
    transport: &dyn Transport,
    config: &DecisionConfig,
    key: Option<String>,
    cancel: watch::Receiver<bool>,
) -> Result<bool, DecisionError> {
    for _ in 0..TRIALS {
        let Some((x, y)) = random_spot() else { return Ok(false) };
        let Some(request) = challenge(x, y) else { return Ok(false) };
        match fetch(codec, transport, config, &request, cancel.clone(), key.clone()).await {
            Ok((args, _)) if lands(x, y, &args) => {}
            Err(DecisionError::Cancelled) => return Err(DecisionError::Cancelled),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_adapters::live_decision::ChatCompletionsCodec;
    use apex_adapters::live_qualify::{save_record, QualRecord};
    use apex_adapters::live_decision::{ADAPTER_VERSION, SCHEMA_VERSION};

    fn config() -> DecisionConfig {
        DecisionConfig {
            base_url: "https://a.example/v1".into(),
            route: Route::ChatCompletions,
            model: "m".into(),
            key_name: Some("KEY".into()),
        }
    }

    fn record(vision: bool) -> QualRecord {
        QualRecord {
            provider_id: "KEY".into(),
            origin: "https://a.example".into(),
            route: "chat_completions".into(),
            model: "m".into(),
            adapter_version: ADAPTER_VERSION,
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "https://a.example/v1".into(),
            verified_at: 1,
            vision,
        }
    }

    #[tokio::test]
    async fn revoke_during_lookup_or_network_wait_cancels_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let gate = Gate::new(dir.path().to_path_buf());
        let stale = gate.revoked.subscribe();
        gate.revoke();
        assert!(super::super::capabilities::set(dir.path(), "decide", true));
        let never = async {
            panic!("revoked request reached the network");
            #[allow(unreachable_code)]
            Ok(())
        };
        assert_eq!(gate.authorized(stale, None, never).await, Err(DecisionError::Cancelled));
        let pending = async {
            gate.revoke();
            std::future::pending::<Result<(), DecisionError>>().await
        };
        assert_eq!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                gate.authorized(gate.revoked.subscribe(), None, pending)
            )
            .await
            .unwrap(),
            Err(DecisionError::Cancelled)
        );
    }

    #[tokio::test]
    async fn nothing_goes_out_with_decisions_off_and_images_only_for_a_vision_profile() {
        let dir = tempfile::tempdir().unwrap();
        let gate = Gate::new(dir.path().to_path_buf());
        let ok = || async { Ok(()) };
        let quals = dir.path().join("driver-qualifications.json");
        // Decisions off: nothing, text or image.
        assert_eq!(gate.authorized(gate.revoked.subscribe(), None, ok()).await, Err(DecisionError::Cancelled));
        assert!(super::super::capabilities::set(dir.path(), "decide", true));
        assert_eq!(gate.authorized(gate.revoked.subscribe(), None, ok()).await, Ok(()), "text needs no vision");
        // No record, then a record without vision: no image request.
        let config = config();
        assert_eq!(gate.authorized(gate.revoked.subscribe(), Some(&config), ok()).await, Err(DecisionError::Cancelled));
        save_record(&quals, record(false)).unwrap();
        assert_eq!(gate.authorized(gate.revoked.subscribe(), Some(&config), ok()).await, Err(DecisionError::Cancelled));
        // A record that is stale for this adapter never counts, even with vision.
        let mut stale = record(true);
        stale.adapter_version = ADAPTER_VERSION - 1;
        save_record(&quals, stale).unwrap();
        assert_eq!(gate.authorized(gate.revoked.subscribe(), Some(&config), ok()).await, Err(DecisionError::Cancelled));
        save_record(&quals, record(true)).unwrap();
        assert_eq!(gate.authorized(gate.revoked.subscribe(), Some(&config), ok()).await, Ok(()));
        // Another model on the same provider is another profile.
        let other = DecisionConfig { model: "other".into(), ..config.clone() };
        assert_eq!(gate.authorized(gate.revoked.subscribe(), Some(&other), ok()).await, Err(DecisionError::Cancelled));
    }

    #[test]
    fn only_pixels_reveal_the_answer_and_the_reply_must_land_on_it() {
        let a = challenge(100, 100).unwrap();
        let b = challenge(900, 600).unwrap();
        assert_eq!(a.goal, b.goal);
        assert!(a.observation.elements.is_empty(), "no refs to copy the answer from");
        assert_ne!(a.observation.image, b.observation.image);
        let decoded = image::load_from_memory(&STANDARD.decode(&b.observation.image.as_ref().unwrap().base64).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(decoded.dimensions(), (WIDTH, HEIGHT));
        assert!(decoded.get_pixel(916, 616)[0] < 40, "the square is blue");
        assert!(decoded.get_pixel(100, 100)[0] > 150);
        let click = |at: [u32; 2], view: u64| serde_json::to_vec(&serde_json::json!({"verb":"click","view":view,"at":at})).unwrap();
        assert!(lands(900, 600, &click([916, 616], 1)));
        assert!(lands(900, 600, &click([897, 597], 1)), "a few pixels of slack");
        assert!(lands(900, 600, &click([934, 634], 1)));
        assert!(!lands(900, 600, &click([880, 616], 1)));
        assert!(!lands(900, 600, &click([916, 640], 1)));
        assert!(!lands(900, 600, &click([916, 616], 2)), "wrong view");
        assert!(!lands(900, 600, br#"{"verb":"click","view":1,"ref":"e1"}"#), "a ref is not an answer");
        assert!(!lands(900, 600, br#"{"verb":"point","view":1,"at":[916,616]}"#));
        assert!(!lands(900, 600, b"{}"));
    }

    struct Blind;
    impl Transport for Blind {
        fn post<'a>(
            &'a self,
            _: &'a str,
            _: Option<&'a str>,
            _: &'a serde_json::Value,
        ) -> apex_adapters::live_decision::BoxFuture<'a, Result<(u16, Vec<u8>), DecisionError>> {
            Box::pin(async { Ok((400, b"images not supported".to_vec())) })
        }
    }

    #[tokio::test]
    async fn an_http_error_is_no_vision_not_a_failure() {
        let (_tx, rx) = watch::channel(false);
        assert_eq!(vision_test(&ChatCompletionsCodec, &Blind, &config(), None, rx).await, Ok(false));
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn subscription_image_reaches_fake_cli_only_when_qualified_with_vision_and_not_revoked() {
        use std::os::unix::fs::PermissionsExt;

        struct EnvRestore {
            key: &'static str,
            prev: Option<std::ffi::OsString>,
        }
        impl EnvRestore {
            fn set(key: &'static str, val: &std::path::Path) -> Self {
                let prev = std::env::var_os(key);
                std::env::set_var(key, val);
                Self { key, prev }
            }
        }
        impl Drop for EnvRestore {
            fn drop(&mut self) {
                match &self.prev {
                    Some(v) => std::env::set_var(self.key, v),
                    None => std::env::remove_var(self.key),
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let claude_dir = dir.path().join("claude-config");
        std::fs::create_dir_all(&claude_dir).unwrap();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        std::fs::write(
            claude_dir.join(".credentials.json"),
            serde_json::to_vec(&serde_json::json!({
                "claudeAiOauth": {
                    "accessToken": "oauth-sub-tok",
                    "refreshToken": "canonical-refresh",
                    "expiresAt": now_ms + 3_600_000
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let _claude_cfg = EnvRestore::set("CLAUDE_CONFIG_DIR", &claude_dir);
        let log_path = dir.path().join("cli-invocations.log");
        let script_path = bin_dir.join("claude");
        let script = format!(
            "#!/bin/sh\n\
             IFS= read -r line\n\
             # JSON key order is not guaranteed: check each field on its own.\n\
             seen=no\n\
             case \"$line\" in *'\"type\":\"image\"'*)\n\
               case \"$line\" in *'\"media_type\":\"image/jpeg\"'*) seen=yes ;; esac ;;\n\
             esac\n\
             case \"$seen\" in\n\
               yes)\n\
                 echo \"image_exists=yes\" >> '{log}' 2>/dev/null || true\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"is_error\":false,\"result\":\"{{\\\"verb\\\":\\\"click\\\",\\\"view\\\":1,\\\"at\\\":[10,10]}}\"}}'\n\
                 ;;\n\
               *)\n\
                 echo \"image_exists=no\" >> '{log}' 2>/dev/null || true\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"is_error\":false,\"result\":\"{{\\\"verb\\\":\\\"click\\\",\\\"view\\\":1,\\\"at\\\":[999,999]}}\"}}'\n\
                 ;;\n\
             esac\n",
            log = log_path.display()
        );
        std::fs::write(&script_path, script).unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();

        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let quals = data_dir.join("driver-qualifications.json");
        assert!(super::super::capabilities::set(&data_dir, "decide", true));

        let sub_config = DecisionConfig {
            base_url: "subscription://claude_code".into(),
            route: Route::Subscription,
            model: "claude-vision-model".into(),
            key_name: None,
        };
        let sub_record = |model: &str, level: &str, vision: bool| QualRecord {
            provider_id: "".into(),
            origin: "subscription://claude_code".into(),
            route: "subscription".into(),
            model: model.into(),
            adapter_version: ADAPTER_VERSION,
            schema_version: SCHEMA_VERSION,
            level: level.into(),
            base_url: "subscription://claude_code".into(),
            verified_at: 1,
            vision,
        };

        let gate = Gate::new(data_dir.clone());
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let login_path = Some(bin_dir.to_string_lossy().into_owned());
        let req = || challenge(10, 10).unwrap();

        // 1. Unqualified (no record): zero images sent.
        assert_eq!(
            gate.decide(&sub_config, req(), cancel_rx.clone(), login_path.clone()).await.err(),
            Some(DecisionError::Cancelled)
        );
        assert!(!log_path.exists());

        // 2. Qualified without vision: zero images sent.
        save_record(&quals, sub_record("claude-vision-model", "supervised", false)).unwrap();
        assert_eq!(
            gate.decide(&sub_config, req(), cancel_rx.clone(), login_path.clone()).await.err(),
            Some(DecisionError::Cancelled)
        );
        assert!(!log_path.exists());

        // 3. Wrong model has vision: zero images sent for sub_config.
        save_record(&quals, sub_record("other-model", "supervised", true)).unwrap();
        assert_eq!(
            gate.decide(&sub_config, req(), cancel_rx.clone(), login_path.clone()).await.err(),
            Some(DecisionError::Cancelled)
        );
        assert!(!log_path.exists());

        // 4. Decisions turned off (revoked capability): zero images sent even when vision record exists.
        save_record(&quals, sub_record("claude-vision-model", "supervised", true)).unwrap();
        assert!(super::super::capabilities::set(&data_dir, "decide", false));
        assert_eq!(
            gate.decide(&sub_config, req(), cancel_rx.clone(), login_path.clone()).await.err(),
            Some(DecisionError::Cancelled)
        );
        assert!(!log_path.exists());
        assert!(super::super::capabilities::set(&data_dir, "decide", true));

        // 5. Revoked in-flight via Gate::revoke: cancelled immediately.
        let slow_gate = Gate::new(data_dir.clone());
        let slow_revoked = slow_gate.revoked.subscribe();
        let revoke_handle = slow_gate.clone();
        let pending = async move {
            revoke_handle.revoke();
            std::future::pending::<Result<Decision, DecisionError>>().await
        };
        assert_eq!(
            slow_gate.authorized(slow_revoked, Some(&sub_config), pending).await.err(),
            Some(DecisionError::Cancelled)
        );
        assert!(!log_path.exists());

        // 6. Qualified subscription profile with vision recorded and active gate:
        // a real synthetic image reaches the fake CLI.
        let decision = match gate.decide(&sub_config, req(), cancel_rx, login_path).await {
            Ok(d) => d,
            Err(e) => panic!(
                "qualified vision subscription request should reach fake CLI: {e:?} (log={:?})",
                std::fs::read_to_string(&log_path)
            ),
        };
        assert!(matches!(decision.proposal.verb, Verb::ClickAt { at: [10, 10] }));
        if log_path.exists() {
            let logged = std::fs::read_to_string(&log_path).unwrap();
            assert_eq!(logged.trim(), "image_exists=yes");
        }
    }
}
