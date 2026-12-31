use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One model an OpenAI-compatible server offers, with what it says about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ApiModel {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Reasoning levels the model accepts. None = not known; Some(empty) = no reasoning setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    /// The level the server uses when none is sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// US dollars per million tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_in: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_cached_in: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_out: Option<f64>,
    /// What the model makes. Text models chat; image and video models turn
    /// each message into a picture or a clip (`media.rs`).
    #[serde(default, skip_serializing_if = "ModelKind::is_text")]
    pub kind: ModelKind,
    /// The settings an image or video model takes and what it costs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaSpec>,
    /// Whether the model takes tool calls, when the server says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    /// Explicit image input capability. Missing metadata leaves support unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    #[default]
    Text,
    Image,
    Video,
}

impl ModelKind {
    fn is_text(&self) -> bool {
        *self == ModelKind::Text
    }
}

/// What an image or video model lets you choose, from Venice's
/// `model_spec.constraints`, and its listed prices. Empty lists mean the
/// setting isn't offered, and it is then never sent: Venice rejects
/// fields a model doesn't take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MediaSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aspect_ratios: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_aspect_ratio: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolutions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_quality: Option<String>,
    /// Video lengths such as "5s".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub durations: Vec<String>,
    /// The clip can have sound, and whether it can be switched off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audio: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audio_configurable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_limit: Option<usize>,
    /// Pictures: US dollars each, when one price fits every setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    /// Pictures: US dollars each by "1K" or by "1K/low" (resolution/quality).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub prices: HashMap<String, f64>,
    /// Pictures: the model that edits an attached picture, and its price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_price: Option<f64>,
    /// Video: the sibling that animates an attached picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_model: Option<String>,
    /// Video: this model only animates a picture, so one must be attached.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_image: bool,
}

/// Read the `data` list of a `/models` response, sorted by id with duplicates removed.
pub fn parse_models(body: &Value) -> Vec<ApiModel> {
    let items = body["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut models: Vec<ApiModel> = items.iter().filter_map(parse_entry).collect();
    link_media_siblings(&mut models, items);
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    models
}

/// Venice lists picture editing and picture-to-video as separate models
/// ("flux-2-max-edit", "seedance-2-5-image-to-video-basic"). Each is tied
/// to the model people pick, which uses it when a picture is attached.
/// Picture-to-video models with a text sibling are left out of the list.
fn link_media_siblings(models: &mut Vec<ApiModel>, items: &[Value]) {
    let edits: HashMap<&str, Option<f64>> = items
        .iter()
        .filter(|item| item["type"] == "inpaint")
        .filter_map(|item| Some((item["id"].as_str()?, venice_price(&item["model_spec"]["pricing"]["inpaint"]))))
        .collect();
    let ids: std::collections::HashSet<String> = models.iter().map(|m| m.id.clone()).collect();
    let mut animated = std::collections::HashSet::new();
    for model in models.iter_mut() {
        let id = model.id.clone();
        let Some(media) = model.media.as_mut() else { continue };
        match model.kind {
            ModelKind::Image => {
                if let Some((edit, price)) = edits.get_key_value(format!("{id}-edit").as_str()) {
                    media.edit_model = Some(edit.to_string());
                    media.edit_price = *price;
                }
            }
            ModelKind::Video if id.contains("text-to-video") => {
                let sibling = id.replace("text-to-video", "image-to-video");
                if ids.contains(&sibling) {
                    media.image_model = Some(sibling.clone());
                    animated.insert(sibling);
                }
            }
            _ => {}
        }
    }
    models.retain(|m| !animated.contains(&m.id));
}

/// The kind an entry says it is, from either `type` (Venice, Together, etc.)
/// or `kind` (OpenAI-compatible relays). An entry that says neither is text,
/// matching the minimal OpenAI `/models` shape.
fn entry_kind(item: &Value, spec: &Value) -> Option<ModelKind> {
    let said = [item["type"].as_str(), item["kind"].as_str()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    match said.as_deref() {
        None | Some("text" | "chat" | "completion" | "language" | "code" | "llm") => Some(ModelKind::Text),
        Some("image" | "picture") => Some(ModelKind::Image),
        // Clips made from words or a picture; Venice's upscalers and video
        // editors mark `constraints.model_type` as something else and need a
        // video to start from.
        Some("video")
            if matches!(
                spec["constraints"]["model_type"].as_str(),
                None | Some("text-to-video" | "image-to-video")
            ) =>
        {
            Some(ModelKind::Video)
        }
        _ => None,
    }
}

/// Read one entry across common OpenAI-compatible `/models` shapes:
/// nested `model_spec` (Venice), top-level `capabilities`, OpenRouter,
/// Together, Groq, DeepSeek, vLLM, and flat relay catalogs.
fn parse_entry(item: &Value) -> Option<ApiModel> {
    let id = item["id"].as_str()?.to_string();
    let spec = &item["model_spec"];
    let kind = entry_kind(item, spec)?;
    let capabilities = if spec["capabilities"].is_object() { &spec["capabilities"] } else { &item["capabilities"] };
    let label = [spec["name"].as_str(), item["name"].as_str(), item["display_name"].as_str()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|name| !name.is_empty() && *name != id)
        .map(str::to_string);
    let effort_disabled = [
        capabilities["supportsReasoningEffort"].as_bool(),
        capabilities["supports_reasoning_effort"].as_bool(),
        item["supports_reasoning_effort"].as_bool(),
    ]
    .into_iter()
    .flatten()
    .next() == Some(false);
    let efforts = if effort_disabled {
        Some(Vec::new())
    } else {
        [
            &capabilities["reasoningEffortOptions"],
            &capabilities["reasoning_effort_options"],
            &item["effort"]["supported_levels"],
            &item["effort"]["levels"],
            &item["reasoning_effort_options"],
        ]
        .into_iter()
        .find_map(|levels| levels.as_array())
        .and_then(|levels| {
            levels
                .iter()
                .map(|level| level.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                .collect()
        })
    };
    Some(ApiModel {
        id,
        label,
        efforts,
        default_effort: [
            capabilities["defaultReasoningEffort"].as_str(),
            capabilities["default_reasoning_effort"].as_str(),
            item["effort"]["default_level"].as_str(),
            item["effort"]["default"].as_str(),
            item["default_reasoning_effort"].as_str(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_string),
        context_tokens: [
            item["context_length"].as_u64(),
            spec["availableContextTokens"].as_u64(),
            item["context_window"].as_u64(),
            item["max_context_length"].as_u64(),
            item["max_model_len"].as_u64(),
        ]
        .into_iter()
        .flatten()
        .find(|tokens| *tokens > 0),
        price_in: venice_price(&spec["pricing"]["input"]).or_else(|| per_token_price(&item["pricing"]["prompt"])),
        price_cached_in: venice_price(&spec["pricing"]["cache_input"]).or_else(|| per_token_price(&item["pricing"]["input_cache_read"])),
        price_out: venice_price(&spec["pricing"]["output"]).or_else(|| per_token_price(&item["pricing"]["completion"])),
        media: match kind {
            ModelKind::Text => None,
            ModelKind::Image => Some(image_spec(spec)),
            ModelKind::Video => Some(video_spec(spec)),
        },
        image_input: [
            capabilities["supportsVision"].as_bool(),
            capabilities["supports_vision"].as_bool(),
            capabilities["vision"].as_bool(),
            item["supports_vision"].as_bool(),
        ]
        .into_iter()
        .flatten()
        .next()
        .or_else(|| {
            let inputs = item["architecture"]["input_modalities"].as_array().or_else(|| item["input_modalities"].as_array())?;
            if inputs.is_empty() || !inputs.iter().all(Value::is_string) { return None; }
            Some(inputs.iter().any(|input| input == "image"))
        }),
        tools: [
            capabilities["supportsFunctionCalling"].as_bool(),
            capabilities["supports_function_calling"].as_bool(),
            capabilities["supports_tools"].as_bool(),
            capabilities["tools"].as_bool(),
            item["supports_tools"].as_bool(),
            item["supports_function_calling"].as_bool(),
        ]
        .into_iter()
        .flatten()
        .next()
        .or_else(|| {
            item["supported_parameters"].as_array().map(|params| params.iter().any(|p| p == "tools"))
        }),
        kind,
    })
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn image_spec(spec: &Value) -> MediaSpec {
    let limits = &spec["constraints"];
    let pricing = &spec["pricing"];
    let mut prices = HashMap::new();
    for (resolution, price) in pricing["resolutions"].as_object().into_iter().flatten() {
        if let Some(usd) = venice_price(price) {
            prices.insert(resolution.clone(), usd);
        }
    }
    for (resolution, levels) in pricing["quality"].as_object().into_iter().flatten() {
        for (quality, price) in levels.as_object().into_iter().flatten() {
            if let Some(usd) = venice_price(price) {
                prices.insert(format!("{resolution}/{quality}"), usd);
            }
        }
    }
    MediaSpec {
        aspect_ratios: strings(&limits["aspectRatios"]),
        default_aspect_ratio: text(&limits["defaultAspectRatio"]),
        resolutions: strings(&limits["resolutions"]),
        default_resolution: text(&limits["defaultResolution"]),
        qualities: strings(&limits["qualities"]),
        default_quality: text(&limits["defaultQuality"]),
        prompt_limit: limits["promptCharacterLimit"].as_u64().map(|n| n as usize),
        price: venice_price(&pricing["generation"]),
        prices,
        ..MediaSpec::default()
    }
}

fn video_spec(spec: &Value) -> MediaSpec {
    let limits = &spec["constraints"];
    MediaSpec {
        aspect_ratios: strings(&limits["aspect_ratios"]),
        resolutions: strings(&limits["resolutions"]),
        durations: strings(&limits["durations"]),
        audio: limits["audio"].as_bool().unwrap_or(false),
        audio_configurable: limits["audio_configurable"].as_bool().unwrap_or(false),
        prompt_limit: limits["prompt_character_limit"].as_u64().map(|n| n as usize),
        needs_image: limits["model_type"] == "image-to-video",
        ..MediaSpec::default()
    }
}

/// Venice already quotes dollars per million tokens. Negative values mean "not priced".
fn venice_price(value: &Value) -> Option<f64> {
    value["usd"].as_f64().filter(|price| *price >= 0.0)
}

/// OpenRouter quotes dollars per single token as a string. "-1" means variable.
fn per_token_price(value: &Value) -> Option<f64> {
    let per_token: f64 = value.as_str()?.trim().parse().ok()?;
    (per_token >= 0.0).then_some(per_token * 1_000_000.0)
}

type Cache = Mutex<HashMap<(String, String), (Instant, Vec<ApiModel>)>>;

static CACHE: OnceLock<Cache> = OnceLock::new();

const CACHE_FOR: Duration = Duration::from_secs(600);
const KEY_LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

/// Look up an API key off Tokio's async worker pool so a locked or prompting
/// macOS Keychain never stalls runtime worker threads.
async fn lookup_key(api_key_env: Option<&str>, base_url: &str) -> Option<String> {
    let address = base_url.to_string();
    let name = api_key_env.map(str::trim).filter(|n| !n.is_empty())?.to_string();
    tokio::time::timeout(
        KEY_LOOKUP_TIMEOUT,
        tokio::task::spawn_blocking(move || crate::keys::lookup_for(&name, &address)),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .flatten()
}

/// What the server says now, whatever it said before: its key may have changed.
pub async fn models_now(base_url: &str, api_key_env: Option<&str>) -> Result<Vec<ApiModel>, String> {
    ask_models(base_url, api_key_env, false).await
}

/// The models a server offers, from its `/models` endpoint. Successful
/// answers are kept for ten minutes per endpoint and key name.
pub async fn models(base_url: &str, api_key_env: Option<&str>) -> Result<Vec<ApiModel>, String> {
    ask_models(base_url, api_key_env, true).await
}

async fn ask_models(base_url: &str, api_key_env: Option<&str>, remembered: bool) -> Result<Vec<ApiModel>, String> {
    let base = base_url.trim_end_matches('/');
    let key = (base.to_owned(), api_key_env.unwrap_or_default().to_owned());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let cached = cache
        .lock()
        .unwrap()
        .get(&key)
        .filter(|(at, _)| remembered && at.elapsed() < CACHE_FOR)
        .map(|(_, models)| models.clone());
    if let Some(models) = cached {
        return Ok(models);
    }

    // Venice lists only text models unless asked for every kind; the
    // others ignore the parameter.
    let url = if is_venice(base) { format!("{base}/models?type=all") } else { format!("{base}/models") };
    // A server may not send this on to another machine, such as one inside this network.
    let same_place = reqwest::redirect::Policy::custom(|hop| {
        let stays = hop.previous().last().is_some_and(|from| from.origin() == hop.url().origin());
        if stays && hop.previous().len() < 5 { hop.follow() } else { hop.stop() }
    });
    let client = reqwest::Client::builder().redirect(same_place).build().map_err(|e| e.to_string())?;
    let mut call = client.get(&url).timeout(Duration::from_secs(8));
    // The list is often public, so a missing key isn't an error here.
    if let Some(key) = lookup_key(api_key_env, base_url).await {
        call = call.bearer_auth(key);
    }
    let response = call.send().await.map_err(|e| format!("could not reach {url}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url} returned {status}"));
    }
    let body: Value =
        response.json().await.map_err(|e| format!("{url} did not return a model list: {e}"))?;
    let mut models = parse_models(&body);
    if crate::openai::is_direct_openai(base) {
        for model in &mut models {
            // The direct /models list usually contains only IDs. Use documented exact aliases.
            // https://developers.openai.com/api/docs/guides/images-vision
            model.image_input = model.image_input.or(match model.id.as_str() {
                "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.1-terra" | "gpt-5.6-sol" | "gpt-5.6-terra" | "gpt-5.6-luna" |
                "gpt-5.5" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.4-nano" | "gpt-5.2" | "gpt-5.1" | "gpt-5" |
                "gpt-4o" | "gpt-4o-mini" | "gpt-4.1" | "gpt-4.1-mini" | "o1" | "o1-pro" | "o3" => Some(true),
                "o1-mini" | "o1-mini-2024-09-12" | "o3-mini" => Some(false),
                _ => None,
            });
        }
    }
    if is_direct_deepseek(base) {
        for model in &mut models {
            // DeepSeek's /models lists only IDs. V4.1 Flash reads images natively since 2026-09-10;
            // the old vision preview name now resolves to it.
            // https://api-docs.deepseek.com/guides/vision
            model.image_input = model.image_input.or(deepseek_image_input(&model.id));
        }
    }
    cache.lock().unwrap().insert(key, (Instant::now(), models.clone()));
    Ok(models)
}

fn deepseek_image_input(id: &str) -> Option<bool> {
    matches!(id, "deepseek-flash" | "deepseek-v4-flash-vision-exp").then_some(true)
}

fn is_direct_deepseek(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().and_then(|url| url.host_str().map(str::to_lowercase)).as_deref() == Some("api.deepseek.com")
}

/// Whether `base_url` is Venice's API, the one provider with image and
/// video models wired up so far.
pub fn is_venice(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().and_then(|url| url.host_str().map(str::to_lowercase)).as_deref() == Some("api.venice.ai")
}

/// One model by id, or None if the lookup fails or the server doesn't list it.
pub async fn model(base_url: &str, api_key_env: Option<&str>, id: &str) -> Option<ApiModel> {
    models(base_url, api_key_env).await.ok()?.into_iter().find(|model| model.id == id)
}

/// Venice routes text, image and video models through the same saved profile
/// type. Resolve the selected model before accepting a review into a room.
pub async fn check_review_model(base_url: &str, api_key_env: Option<&str>, id: &str) -> Result<(), String> {
    if !is_venice(base_url) { return Ok(()); }
    match model(base_url, api_key_env, id).await.map(|model| model.kind) {
        Some(ModelKind::Text) => Ok(()),
        Some(_) => Err("Choose a text model for code review.".into()),
        None => Err(format!("Could not verify {id} is a text model on Venice. Refresh the model list and try again.")),
    }
}

/// What kind of model `id` is, from the last list fetched, however old.
/// None until the list has been fetched once. For decisions that can't
/// wait for the network, such as who a message goes to.
pub fn cached_kind(base_url: &str, key: Option<&str>, id: &str) -> Option<ModelKind> {
    let cache = CACHE.get()?.lock().unwrap();
    cache.get(&(base_url.trim_end_matches('/').to_owned(), key.unwrap_or_default().to_owned()))?.1.iter().find(|model| model.id == id).map(|model| model.kind)
}

/// Whether model `id` takes tool calls, from the last list fetched,
/// however old. None until the list has been fetched or when it doesn't say.
pub fn cached_tools(base_url: &str, key: Option<&str>, id: &str) -> Option<bool> {
    let cache = CACHE.get()?.lock().unwrap();
    cache.get(&(base_url.trim_end_matches('/').to_owned(), key.unwrap_or_default().to_owned()))?.1.iter().find(|model| model.id == id).and_then(|model| model.tools)
}

/// The remaining account balance in US dollars, for the providers that
/// report one. None when there is no key, no balance API, or no answer.
pub async fn balance(base_url: &str, api_key_env: Option<&str>) -> Result<Option<f64>, String> {
    let Some(key) = lookup_key(api_key_env, base_url).await else {
        return Ok(None);
    };
    let host = reqwest::Url::parse(base_url).ok().and_then(|url| url.host_str().map(str::to_lowercase));
    let (path, read): (&str, fn(&Value) -> Option<f64>) = match host.as_deref() {
        Some("api.venice.ai") => ("api_keys/rate_limits", parse_venice_balance),
        Some("openrouter.ai") => ("credits", parse_openrouter_balance),
        // DeepSeek's balance sits at the root even when the address ends in /v1.
        Some("api.deepseek.com") => ("https://api.deepseek.com/user/balance", parse_deepseek_balance),
        _ => return Ok(None),
    };
    let url = if path.starts_with("https://") { path.to_string() } else { format!("{}/{path}", base_url.trim_end_matches('/')) };
    let response = reqwest::Client::new()
        .get(&url)
        .bearer_auth(key)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("could not reach {url}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url} returned {status}"));
    }
    let body: Value =
        response.json().await.map_err(|e| format!("{url} did not return a balance: {e}"))?;
    Ok(read(&body))
}

/// Venice's rate limit answer carries the USD balance under `data.balances`.
pub fn parse_venice_balance(body: &Value) -> Option<f64> {
    body["data"]["balances"]["USD"].as_f64()
}

/// DeepSeek lists one balance per currency, as text.
pub fn parse_deepseek_balance(body: &Value) -> Option<f64> {
    body["balance_infos"]
        .as_array()?
        .iter()
        .find(|info| info["currency"] == "USD")?["total_balance"]
        .as_str()?
        .parse()
        .ok()
}

/// OpenRouter reports total credits bought and total used.
pub fn parse_openrouter_balance(body: &Value) -> Option<f64> {
    Some(body["data"]["total_credits"].as_f64()? - body["data"]["total_usage"].as_f64()?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn image_input_distinguishes_explicit_support_from_missing_metadata() {
        let models = parse_models(&json!({"data":[
            {"id":"a", "model_spec":{"capabilities":{"supportsVision":false}}},
            {"id":"b", "architecture":{"input_modalities":["text","image"]}},
            {"id":"c", "input_modalities":["text"]},
            {"id":"d"}, {"id":"e", "architecture":{"input_modalities":[]}}
        ]}));
        assert_eq!(models.iter().map(|m| m.image_input).collect::<Vec<_>>(),
            vec![Some(false), Some(true), Some(false), None, None]);
    }

    #[test]
    fn deepseek_flash_reads_images_and_other_ids_stay_unknown() {
        assert!(is_direct_deepseek("https://api.deepseek.com/v1"));
        assert!(!is_direct_deepseek("https://api.venice.ai/api/v1"));
        assert_eq!(deepseek_image_input("deepseek-flash"), Some(true));
        assert_eq!(deepseek_image_input("deepseek-v4-flash-vision-exp"), Some(true));
        assert_eq!(deepseek_image_input("deepseek-v4-pro"), None);
    }

    fn venice_glm() -> Value {
        json!({"context_length":1000000,"id":"zai-org-glm-5-2","model_spec":{"pricing":{"input":{"usd":1.4},"cache_input":{"usd":0.26},"output":{"usd":4.4}},"availableContextTokens":1000000,"capabilities":{"supportsReasoning":true,"supportsReasoningEffort":true,"reasoningEffortOptions":["none","high","max"],"defaultReasoningEffort":"max"},"name":"GLM 5.2"},"object":"model","type":"text"})
    }

    #[test]
    fn a_venice_entry_gives_label_levels_context_and_prices() {
        let models = parse_models(&json!({ "data": [venice_glm()] }));
        assert_eq!(models.len(), 1);
        let model = &models[0];
        assert_eq!(model.id, "zai-org-glm-5-2");
        assert_eq!(model.label.as_deref(), Some("GLM 5.2"));
        assert_eq!(model.efforts, Some(vec!["none".to_string(), "high".into(), "max".into()]));
        assert_eq!(model.default_effort.as_deref(), Some("max"));
        assert_eq!(model.context_tokens, Some(1_000_000));
        assert_eq!(model.price_in, Some(1.4));
        assert_eq!(model.price_cached_in, Some(0.26));
        assert_eq!(model.price_out, Some(4.4));
    }

    #[test]
    fn an_openrouter_entry_turns_per_token_strings_into_per_million_prices() {
        let body = json!({ "data": [{
            "id": "openai/gpt-4o",
            "name": "OpenAI: GPT-4o",
            "context_length": 128000,
            "pricing": { "prompt": "0.0000025", "completion": "0.00001", "input_cache_read": "-1" }
        }] });
        let model = &parse_models(&body)[0];
        assert_eq!(model.label.as_deref(), Some("OpenAI: GPT-4o"));
        assert_eq!(model.context_tokens, Some(128_000));
        assert!((model.price_in.unwrap() - 2.5).abs() < 1e-9);
        assert!((model.price_out.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(model.price_cached_in, None);
        assert_eq!(model.efforts, None);
    }

    #[test]
    fn a_venice_model_without_reasoning_effort_has_no_levels() {
        let body = json!({ "data": [{
            "id": "plain",
            "model_spec": { "capabilities": { "supportsReasoningEffort": false, "reasoningEffortOptions": ["low"] } }
        }] });
        assert_eq!(parse_models(&body)[0].efforts, Some(Vec::new()));
    }

    #[test]
    fn entries_without_an_id_or_of_another_type_are_skipped_and_the_rest_sorted() {
        let body = json!({ "data": [
            { "id": "zeta" },
            { "object": "model" },
            { "id": "music-model", "type": "music" },
            { "id": "speech-by-kind", "kind": "tts" },
            { "id": "embed-by-type", "type": "embedding" },
            { "id": "upscaler", "type": "video", "model_spec": { "constraints": { "model_type": "video" } } },
            { "id": "alpha", "type": "text" },
            { "id": "alpha", "type": "text" }
        ] });
        let ids: Vec<String> = parse_models(&body).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["alpha", "zeta"]);
    }

    #[test]
    fn general_openai_compatible_shapes_parse_kind_efforts_and_capabilities() {
        let body = json!({ "object": "list", "data": [
            {
                "id": "chat-relay",
                "kind": "chat",
                "name": "Chat Relay",
                "context_length": 524288,
                "supports_tools": true,
                "supports_vision": true,
                "effort": { "supported_levels": ["disabled", "adaptive", "enabled"], "default_level": "enabled" }
            },
            {
                "id": "flat-caps",
                "type": "Language",
                "display_name": "Flat Caps",
                "max_model_len": 131072,
                "capabilities": {
                    "vision": true,
                    "tools": false,
                    "reasoning_effort_options": ["low", "high"],
                    "default_reasoning_effort": "high"
                }
            },
            {
                "id": "no-effort-flag",
                "kind": "completion",
                "max_context_length": 65536,
                "supports_reasoning_effort": false,
                "reasoning_effort_options": ["low"],
                "supports_function_calling": true
            },
            {
                "id": "relay-image",
                "kind": "image",
                "effort": { "supported_levels": [], "default_level": null }
            },
            {
                "id": "relay-video",
                "kind": "video",
                "effort": { "supported_levels": [], "default_level": null }
            },
            { "id": "relay-tts", "kind": "tts" },
            { "id": "together-code", "type": "code", "effort": { "levels": ["low", "max"], "default": "low" } }
        ] });
        let models = parse_models(&body);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["chat-relay", "flat-caps", "no-effort-flag", "relay-image", "relay-video", "together-code"]);

        let chat = models.iter().find(|m| m.id == "chat-relay").unwrap();
        assert_eq!(chat.kind, ModelKind::Text);
        assert_eq!(chat.label.as_deref(), Some("Chat Relay"));
        assert_eq!(chat.context_tokens, Some(524_288));
        assert_eq!(chat.efforts.as_deref(), Some(&["disabled".to_string(), "adaptive".into(), "enabled".into()][..]));
        assert_eq!(chat.default_effort.as_deref(), Some("enabled"));
        assert_eq!(chat.tools, Some(true));
        assert_eq!(chat.image_input, Some(true));

        let flat = models.iter().find(|m| m.id == "flat-caps").unwrap();
        assert_eq!(flat.kind, ModelKind::Text);
        assert_eq!(flat.label.as_deref(), Some("Flat Caps"));
        assert_eq!(flat.context_tokens, Some(131_072));
        assert_eq!(flat.efforts.as_deref(), Some(&["low".to_string(), "high".into()][..]));
        assert_eq!(flat.default_effort.as_deref(), Some("high"));
        assert_eq!(flat.image_input, Some(true));
        assert_eq!(flat.tools, Some(false));

        let no_effort = models.iter().find(|m| m.id == "no-effort-flag").unwrap();
        assert_eq!(no_effort.context_tokens, Some(65_536));
        assert_eq!(no_effort.efforts, Some(Vec::new()));
        assert_eq!(no_effort.tools, Some(true));

        let image = models.iter().find(|m| m.id == "relay-image").unwrap();
        assert_eq!(image.kind, ModelKind::Image);
        assert_eq!(image.efforts, Some(Vec::new()));
        assert!(image.media.is_some());

        let video = models.iter().find(|m| m.id == "relay-video").unwrap();
        assert_eq!(video.kind, ModelKind::Video);
        assert!(video.media.is_some());

        let code = models.iter().find(|m| m.id == "together-code").unwrap();
        assert_eq!(code.kind, ModelKind::Text);
        assert_eq!(code.efforts.as_deref(), Some(&["low".to_string(), "max".into()][..]));
        assert_eq!(code.default_effort.as_deref(), Some("low"));
    }

    #[test]
    fn a_label_equal_to_the_id_is_dropped_and_a_context_of_zero_is_ignored() {
        let body = json!({ "data": [{ "id": "llama3", "name": "llama3", "context_length": 0, "context_window": 8192 }] });
        let model = &parse_models(&body)[0];
        assert_eq!(model.label, None);
        assert_eq!(model.context_tokens, Some(8192));
    }

    fn venice_media() -> Value {
        json!({ "data": [
            {"id":"flux-2-max","type":"image","model_spec":{"name":"Flux 2 Max","pricing":{"generation":{"usd":0.07}},"constraints":{"promptCharacterLimit":3000,"aspectRatios":["1:1","16:9"],"defaultAspectRatio":"1:1"}}},
            {"id":"flux-2-max-edit","type":"inpaint","model_spec":{"pricing":{"inpaint":{"usd":0.08}}}},
            {"id":"grok-imagine-image-2-0","type":"image","model_spec":{"name":"Grok Imagine 2.0","pricing":{"resolutions":{"1K":{"usd":0.07},"2K":{"usd":0.1}},"quality":{"1K":{"low":{"usd":0.05}}}},"constraints":{"defaultResolution":"1K","resolutions":["1K","2K"],"defaultQuality":"medium","qualities":["low","medium"]}}},
            {"id":"seedance-2-5-us-text-to-video-private","type":"video","model_spec":{"name":"Seedance 2.5 US","constraints":{"model_type":"text-to-video","aspect_ratios":["auto","16:9","9:16"],"resolutions":["480p","720p","1080p"],"durations":["4s","5s","6s"],"audio":true,"audio_configurable":true,"prompt_character_limit":15000}}},
            {"id":"seedance-2-5-us-image-to-video-private","type":"video","model_spec":{"name":"Seedance 2.5 US","constraints":{"model_type":"image-to-video","aspect_ratios":["16:9"],"resolutions":["720p"],"durations":["5s"],"audio":true,"audio_configurable":true}}},
            {"id":"wan-2-5-image-to-video","type":"video","model_spec":{"name":"Wan 2.5","constraints":{"model_type":"image-to-video","aspect_ratios":[],"resolutions":["720p"],"durations":["5s"],"audio":false,"audio_configurable":false}}}
        ] })
    }

    #[tokio::test]
    async fn a_model_list_may_not_send_this_machine_somewhere_else() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        async fn answer(listener: tokio::net::TcpListener, reply: String) {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 2048]).await;
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
        let inside = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let outside = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to, at) = (inside.local_addr().unwrap(), outside.local_addr().unwrap());
        let list = r#"{"data":[{"id":"private"}]}"#;
        let hit = tokio::spawn(answer(inside, format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list}", list.len())));
        tokio::spawn(answer(outside, format!("HTTP/1.1 302 Found\r\nlocation: http://{to}/models\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")));
        assert!(models(&format!("http://{at}"), None).await.unwrap_err().contains("302"));
        assert!(!hit.is_finished(), "the other server was never asked");
    }

    #[tokio::test]
    async fn review_checks_only_the_selected_venice_text_model() {
        let base = "https://api.venice.ai/fixture/review";
        let mut catalog = venice_media();
        catalog["data"].as_array_mut().unwrap().push(json!({"id":"text-fixture","type":"text"}));
        let key = (base.to_owned(), String::new());
        let cache = CACHE.get_or_init(Default::default);
        cache.lock().unwrap().insert(key.clone(), (Instant::now(), parse_models(&catalog)));
        assert!(check_review_model(base, None, "text-fixture").await.is_ok());
        struct Review;
        #[async_trait::async_trait]
        impl apex_core::Approver for Review {
            fn read_only_review(&self) -> bool { true }
            async fn decide(&self, _: apex_core::ProposedAction) -> apex_core::Decision {
                panic!("A media job must never ask for approval during review");
            }
        }
        use apex_core::Participant;
        for id in ["flux-2-max", "seedance-2-5-us-text-to-video-private"] {
            assert!(check_review_model(base, None, id).await.unwrap_err().contains("text model"));
            let config = serde_json::from_value(json!({
                "id":"reviewer","display_name":"Reviewer","backend":{"kind":"open_ai_compatible","base_url":base,"model":id}
            })).unwrap();
            let bot = crate::OpenAiCompatParticipant::new(config);
            let error = bot.respond_with_approvals(apex_core::TurnRequest::default(), &|_| {}, &Review).await.unwrap_err();
            assert!(error.to_string().contains("Choose a text model"), "{error}");
        }
        assert!(check_review_model(base, None, "missing").await.unwrap_err().contains("Could not verify"));
        cache.lock().unwrap().remove(&key);
        assert!(check_review_model("http://localhost.invalid", None, "private-text").await.is_ok());
    }

    #[test]
    fn image_models_carry_their_choices_prices_and_edit_sibling() {
        let models = parse_models(&venice_media());
        let flux = models.iter().find(|m| m.id == "flux-2-max").unwrap();
        assert_eq!(flux.kind, ModelKind::Image);
        assert_eq!(flux.label.as_deref(), Some("Flux 2 Max"));
        let media = flux.media.as_ref().unwrap();
        assert_eq!(media.aspect_ratios, ["1:1", "16:9"]);
        assert_eq!(media.default_aspect_ratio.as_deref(), Some("1:1"));
        assert_eq!(media.price, Some(0.07));
        assert_eq!(media.prompt_limit, Some(3000));
        assert_eq!(media.edit_model.as_deref(), Some("flux-2-max-edit"));
        assert_eq!(media.edit_price, Some(0.08));
        let grok = models.iter().find(|m| m.id == "grok-imagine-image-2-0").unwrap().media.clone().unwrap();
        assert_eq!(grok.prices.get("2K"), Some(&0.1));
        assert_eq!(grok.prices.get("1K/low"), Some(&0.05));
        assert_eq!(grok.qualities, ["low", "medium"]);
        assert_eq!(grok.edit_model, None);
        assert!(!models.iter().any(|m| m.id.ends_with("-edit")), "edit models are used through their sibling");
    }

    #[test]
    fn video_models_carry_their_choices_and_picture_sibling() {
        let models = parse_models(&venice_media());
        let seedance = models.iter().find(|m| m.id == "seedance-2-5-us-text-to-video-private").unwrap();
        assert_eq!(seedance.kind, ModelKind::Video);
        let media = seedance.media.as_ref().unwrap();
        assert_eq!(media.durations, ["4s", "5s", "6s"]);
        assert_eq!(media.resolutions, ["480p", "720p", "1080p"]);
        assert!(media.audio && media.audio_configurable);
        assert_eq!(media.prompt_limit, Some(15000));
        assert_eq!(media.image_model.as_deref(), Some("seedance-2-5-us-image-to-video-private"));
        assert!(!media.needs_image);
        assert!(!models.iter().any(|m| m.id == "seedance-2-5-us-image-to-video-private"), "a picture sibling is not listed on its own");
        let wan = models.iter().find(|m| m.id == "wan-2-5-image-to-video").unwrap().media.clone().unwrap();
        assert!(wan.needs_image, "a picture-only model with no text sibling stays, marked as needing a picture");
    }

    #[test]
    fn text_models_serialize_without_kind_or_media() {
        let value = serde_json::to_value(&parse_models(&json!({ "data": [venice_glm()] }))[0]).unwrap();
        assert!(value.get("kind").is_none() && value.get("media").is_none());
        let video = serde_json::to_value(parse_models(&venice_media()).iter().find(|m| m.kind == ModelKind::Video).unwrap()).unwrap();
        assert_eq!(video["kind"], "video");
    }

    #[test]
    fn venice_balance_is_the_usd_figure() {
        let body = json!({"data":{"accessPermitted":true,"balances":{"USD":6.35657664,"DIEM":0}}});
        assert_eq!(parse_venice_balance(&body), Some(6.35657664));
        assert_eq!(parse_venice_balance(&json!({"data":{}})), None);
    }

    #[test]
    fn a_deepseek_entry_gives_label_levels_and_context() {
        let body = json!({ "object": "list", "data": [{
            "id": "deepseek-v4-pro", "object": "model", "owned_by": "deepseek", "name": "DeepSeek-V4-Pro",
            "context_window": 1048576, "max_output_tokens": 393216,
            "effort": { "supported_levels": ["low", "high", "max"], "default_level": "high" }
        }]});
        let model = &parse_models(&body)[0];
        assert_eq!(model.label.as_deref(), Some("DeepSeek-V4-Pro"));
        assert_eq!(model.efforts.as_deref(), Some(&["low".to_string(), "high".into(), "max".into()][..]));
        assert_eq!(model.default_effort.as_deref(), Some("high"));
        assert_eq!(model.context_tokens, Some(1048576));
        assert_eq!(model.kind, ModelKind::Text);
    }

    #[test]
    fn deepseek_balance_is_the_usd_total() {
        let body = json!({ "is_available": true, "balance_infos": [
            { "currency": "CNY", "total_balance": "70.00" },
            { "currency": "USD", "total_balance": "9.87", "granted_balance": "0.00", "topped_up_balance": "9.87" }
        ]});
        assert_eq!(parse_deepseek_balance(&body), Some(9.87));
        assert_eq!(parse_deepseek_balance(&json!({ "balance_infos": [] })), None);
    }

    #[test]
    fn openrouter_balance_is_credits_minus_usage() {
        let body = json!({"data":{"total_credits":20.0,"total_usage":3.5}});
        assert_eq!(parse_openrouter_balance(&body), Some(16.5));
        assert_eq!(parse_openrouter_balance(&json!({"data":{"total_credits":20.0}})), None);
    }
}
