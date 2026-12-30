//! Saved Deck agents and explicit qualification target resolution for ApexDriver.
//!
//! Pure, fail-closed mapping from Deck's saved `ParticipantConfig`s and
//! `driver-qualifications.json` records into non-secret wire payloads for
//! `driver.sock`. Never serializes API keys or environment variable names.
use super::decision::{resolve_profile, Level};
use apex_adapters::live_decision::{subscription_origin, DecisionConfig, Route};
#[cfg(test)]
use apex_adapters::live_decision::{adapter_version_for, ADAPTER_VERSION, SCHEMA_VERSION};
use apex_adapters::live_qualify::{clean_base_url, origin_of, QualRecord};
use apex_core::computer_live::profile_id;
use apex_core::{Access, AgentTool, Backend, ParticipantConfig};
use serde::Serialize;

/// Matches `AGENT_COLORS` in `src/identicon.ts` so older agents keep identical colors.
pub(crate) const AGENT_COLORS: [&str; 8] = [
    "#2dd4bf", "#f59e0b", "#a78bfa", "#f472b6", "#60a5fa", "#a3e635", "#fb7185", "#22d3ee",
];

const MAX_AGENTS: usize = 32;
const MAX_TARGETS: usize = 32;

struct PresetTarget {
    id: &'static str,
    name: &'static str,
    model: &'static str,
    base_url: &'static str,
    route: Route,
    route_str: &'static str,
    key_name: &'static str,
}

const PRESET_TARGETS: &[PresetTarget] = &[
    PresetTarget {
        id: "preset:openai:gpt-4o-mini",
        name: "OpenAI · gpt-4o-mini",
        model: "gpt-4o-mini",
        base_url: "https://api.openai.com/v1",
        route: Route::Responses,
        route_str: "responses",
        key_name: "OPENAI_API_KEY",
    },
    PresetTarget {
        id: "preset:gemini:gemini-2.5-flash",
        name: "Google Gemini · gemini-2.5-flash",
        model: "gemini-2.5-flash",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        route: Route::ChatCompletions,
        route_str: "chat_completions",
        key_name: "GEMINI_API_KEY",
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DriverAgent {
    pub id: String,
    pub name: String,
    pub model: String,
    pub seed: String,
    pub color: String,
    pub full_access: bool,
    pub profile_id: Option<String>,
    pub level: String,
    pub qualifiable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct QualCandidate {
    pub id: String,
    pub name: String,
    pub model: String,
    pub agent_id: Option<String>,
    pub qualified: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

/// 32-bit FNV-1a over UTF-16 code units, matching JS `charCodeAt` in `src/identicon.ts`.
pub(crate) fn fnv1a_32(text: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

pub(crate) fn legacy_appearance(id: &str) -> (String, String) {
    let idx = (fnv1a_32(id) as usize) % AGENT_COLORS.len();
    (id.to_string(), AGENT_COLORS[idx].to_string())
}

fn valid_hex_color(color: &str) -> bool {
    let bytes = color.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn clean_text(text: &str, max_chars: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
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

fn safe_base_url(base_url: &str) -> Option<(String, String)> {
    let cleaned = clean_base_url(base_url)?;
    let origin = origin_of(&cleaned)?;
    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("http://") && !is_loopback_host(&lower["http://".len()..]) {
        return None;
    }
    Some((cleaned, origin))
}

fn route_for_origin(origin: &str) -> (Route, &'static str) {
    if origin == "https://api.openai.com" {
        (Route::Responses, "responses")
    } else {
        (Route::ChatCompletions, "chat_completions")
    }
}

fn qual_level(quals: &[QualRecord], pid: &str, base_url: &str) -> String {
    // Profile IDs omit the path. Match the endpoint consent will actually use.
    match resolve_profile(quals, pid) {
        Some((config, level, _)) if config.base_url == base_url => match level {
            Level::Preview => "preview",
            Level::Supervised => "supervised",
        },
        _ => "none",
    }
    .into()
}

const MAX_MODEL_ID_CHARS: usize = 80;

/// Returns a concrete, pinned model ID for a subscription CLI agent.
/// Empty values, the literal `"default"`, control characters, or IDs longer
/// than [`MAX_MODEL_ID_CHARS`] are rejected rather than truncated, so two
/// distinct IDs sharing an 80-character prefix can never collide onto the same
/// qualification key.
fn concrete_subscription_model(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.chars().count() > MAX_MODEL_ID_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_string())
}

pub(crate) fn model_label(backend: &Backend) -> String {
    match backend {
        Backend::OpenAiCompatible { model, .. } => {
            let clean = clean_text(model, 80);
            if clean.is_empty() { "API model".into() } else { clean }
        }
        Backend::Agent { tool, model } => {
            if let Some(m) = model.as_deref().map(|s| clean_text(s, 80)).filter(|s| !s.is_empty()) {
                return m;
            }
            match tool {
                AgentTool::ClaudeCode => "Claude".into(),
                AgentTool::Codex => "Codex".into(),
                AgentTool::Gemini => "Gemini".into(),
                AgentTool::Grok => "Grok".into(),
                AgentTool::Muse => "Muse".into(),
            }
        }
        Backend::Cli { program, .. } => {
            let clean = clean_text(program, 80);
            if clean.is_empty() { "CLI".into() } else { clean }
        }
        Backend::Scripted { .. } => "Scripted".into(),
    }
}

pub(crate) fn load_driver_agents(
    saved: &[ParticipantConfig],
    quals: &[QualRecord],
    has_key: impl Fn(&str) -> bool,
) -> (Vec<DriverAgent>, Vec<QualCandidate>) {
    let mut agents = Vec::new();
    let mut candidates = Vec::new();

    for p in saved {
        if p.media.is_some() || matches!(p.backend, Backend::Scripted { .. }) {
            continue;
        }
        let id = clean_text(p.id.as_str(), 128);
        if id.is_empty() {
            continue;
        }
        let name = {
            let n = clean_text(&p.display_name, 80);
            if n.is_empty() { id.chars().take(80).collect() } else { n }
        };
        let (fallback_seed, fallback_color) = legacy_appearance(&id);
        let (seed, color) = match &p.appearance {
            Some(app) => {
                let s = clean_text(&app.seed, 128);
                let seed = if s.is_empty() { fallback_seed } else { s };
                let color = if valid_hex_color(&app.color) {
                    app.color.to_ascii_lowercase()
                } else {
                    fallback_color
                };
                (seed, color)
            }
            None => (fallback_seed, fallback_color),
        };
        let model = model_label(&p.backend);
        let full_access = p.access == Access::Full;

        let mut pid_out: Option<String> = None;
        let mut level = "none".to_string();
        let mut qualifiable = false;
        let mut route_kind: Option<String> = None;

        match &p.backend {
            Backend::OpenAiCompatible {
                base_url,
                model: raw_model,
                api_key_env,
            } => {
                route_kind = Some("api".into());
                let trimmed_model = clean_text(raw_model, 80);
                if !trimmed_model.is_empty() {
                    if let Some((cleaned_url, origin)) = safe_base_url(base_url) {
                        let (_, route_str) = route_for_origin(&origin);
                        let trimmed_key = api_key_env
                            .as_deref()
                            .map(str::trim)
                            .filter(|k| !k.is_empty());
                        let key_name = trimmed_key.unwrap_or("");
                        let pid = profile_id(key_name, &origin, route_str, &trimmed_model);
                        level = qual_level(quals, &pid, &cleaned_url);
                        pid_out = Some(pid);
                        let key_ok = match trimmed_key {
                            Some(k) => has_key(k),
                            None => true,
                        };
                        qualifiable = key_ok;
                        if qualifiable && candidates.len() < MAX_TARGETS {
                            let target_id = format!("agent:{id}");
                            if target_id.chars().count() <= 128 {
                                candidates.push(QualCandidate {
                                    id: target_id,
                                    name: format!("{name} · {trimmed_model}").chars().take(80).collect(),
                                    model: trimmed_model,
                                    agent_id: Some(id.clone()),
                                    qualified: level.clone(),
                                    route: Some("api".into()),
                                });
                            }
                        }
                    }
                }
            }
            Backend::Agent { tool, model: raw_model } => {
                route_kind = Some("subscription".into());
                if let Some(model_key) = concrete_subscription_model(raw_model.as_deref()) {
                    let origin = subscription_origin(*tool);
                    let pid = profile_id("", &origin, "subscription", &model_key);
                    level = qual_level(quals, &pid, &origin);
                    pid_out = Some(pid);
                    qualifiable = true;
                    if candidates.len() < MAX_TARGETS {
                        let target_id = format!("agent:{id}");
                        if target_id.chars().count() <= 128 {
                            candidates.push(QualCandidate {
                                id: target_id,
                                name: format!("{name} · {model_key}").chars().take(80).collect(),
                                model: model_key,
                                agent_id: Some(id.clone()),
                                qualified: level.clone(),
                                route: Some("subscription".into()),
                            });
                        }
                    }
                }
            }
            _ => {}
        }

        if agents.len() < MAX_AGENTS {
            agents.push(DriverAgent {
                id,
                name,
                model,
                seed,
                color,
                full_access,
                profile_id: pid_out,
                level,
                qualifiable,
                route: route_kind,
            });
        }
    }

    for preset in PRESET_TARGETS {
        if candidates.len() >= MAX_TARGETS {
            break;
        }
        if !has_key(preset.key_name) {
            continue;
        }
        if let Some((cleaned_url, origin)) = safe_base_url(preset.base_url) {
            let pid = profile_id(preset.key_name, &origin, preset.route_str, preset.model);
            let qualified = qual_level(quals, &pid, &cleaned_url);
            candidates.push(QualCandidate {
                id: preset.id.to_string(),
                name: preset.name.to_string(),
                model: preset.model.to_string(),
                agent_id: None,
                qualified,
                route: Some("api".into()),
            });
        }
    }

    (agents, candidates)
}

/// Match the saved identity and the qualified endpoint, including its path.
/// Presets and agents sharing a provider/model have the same profile hash.
/// Never use that hash alone to select whose permission to apply.
pub(super) fn full_access_matches(
    saved: &[ParticipantConfig], id: &str, profile: &str, qualified: &DecisionConfig,
) -> bool {
    let mut matches = saved.iter().filter(|p| clean_text(p.id.as_str(), 128) == id);
    let Some(agent) = matches.next() else { return false };
    if matches.next().is_some() || id.is_empty() || agent.id.as_str() != id || agent.access != Access::Full {
        return false;
    }
    if let Backend::OpenAiCompatible { model, .. } = &agent.backend {
        if model.trim() != clean_text(model, MAX_MODEL_ID_CHARS) { return false }
    }
    let Some((config, route)) = resolve_qual_target(&format!("agent:{id}"), std::slice::from_ref(agent), |_| true)
        else { return false };
    let Some(origin) = origin_of(&config.base_url) else { return false };
    config.route == qualified.route && config.base_url == qualified.base_url
        && config.model == qualified.model && config.key_name == qualified.key_name
        && profile_id(config.key_name.as_deref().unwrap_or(""), &origin, route, &config.model) == profile
}

pub(crate) fn resolve_qual_target(
    target_id: &str,
    saved: &[ParticipantConfig],
    has_key: impl Fn(&str) -> bool,
) -> Option<(DecisionConfig, &'static str)> {
    if let Some(agent_id) = target_id.strip_prefix("agent:") {
        let p = saved
            .iter()
            .find(|p| p.media.is_none() && p.id.as_str() == agent_id)?;
        return match &p.backend {
            Backend::OpenAiCompatible {
                base_url,
                model,
                api_key_env,
            } => {
                let clean_model = clean_text(model, 80);
                if clean_model.is_empty() {
                    return None;
                }
                let (cleaned_url, origin) = safe_base_url(base_url)?;
                let (route, route_str) = route_for_origin(&origin);
                let key_name = api_key_env
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string);
                if let Some(ref k) = key_name {
                    if !has_key(k) {
                        return None;
                    }
                }
                Some((
                    DecisionConfig {
                        base_url: cleaned_url,
                        route,
                        model: clean_model,
                        key_name,
                    },
                    route_str,
                ))
            }
            Backend::Agent { tool, model } => {
                let model_key = concrete_subscription_model(model.as_deref())?;
                Some((
                    DecisionConfig {
                        base_url: subscription_origin(*tool),
                        route: Route::Subscription,
                        model: model_key,
                        key_name: None,
                    },
                    "subscription",
                ))
            }
            _ => None,
        };
    }

    for preset in PRESET_TARGETS {
        if target_id == preset.id {
            if !has_key(preset.key_name) {
                return None;
            }
            let (cleaned_url, _) = safe_base_url(preset.base_url)?;
            return Some((
                DecisionConfig {
                    base_url: cleaned_url,
                    route: preset.route,
                    model: preset.model.to_string(),
                    key_name: Some(preset.key_name.to_string()),
                },
                preset.route_str,
            ));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::MediaSettings;

    fn api_agent(id: &str, name: &str, access: Access, base_url: &str, model: &str, key: Option<&str>) -> ParticipantConfig {
        let mut p: ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": id,
            "display_name": name,
            "backend": {
                "kind": "open_ai_compatible",
                "base_url": base_url,
                "model": model,
                "api_key_env": key,
            },
            "persona": "",
            "access": access,
            "appearance": {
                "seed": format!("seed-{id}"),
                "color": "#EB2438",
            }
        }))
        .unwrap();
        p.media = None;
        p
    }

    fn cli_agent(id: &str, name: &str, tool: AgentTool, model: Option<&str>, access: Access) -> ParticipantConfig {
        let mut p: ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": id,
            "display_name": name,
            "backend": { "kind": "agent", "tool": tool, "model": model },
            "persona": "",
            "access": access,
        }))
        .unwrap();
        p.media = None;
        p
    }

    #[test]
    fn automatic_actions_require_the_exact_saved_full_agent_and_qualified_endpoint() {
        let agent = api_agent("driver", "Driver", Access::Full, "https://example.org/api", "m", None);
        let (config, route) = resolve_qual_target("agent:driver", &[agent.clone()], |_| true).unwrap();
        let pid = profile_id("", "https://example.org", route, "m");
        let check = |agents: &[ParticipantConfig]| full_access_matches(agents, "driver", &pid, &config);
        assert!(check(&[agent.clone()]));
        assert!(!check(&[]));
        assert!(!check(&[agent.clone(), agent.clone()]));
        assert!(!full_access_matches(&[agent.clone()], "other", &pid, &config));
        assert!(!full_access_matches(&[agent.clone()], "driver", "not-qualified", &config));
        let other = api_agent("driver", "Driver", Access::Full, "https://example.org/other", "m", None);
        assert!(!check(&[other]));
        for access in [Access::Read, Access::Ask, Access::Edits] {
            let mut restricted = agent.clone();
            restricted.access = access;
            assert!(!check(&[restricted]));
        }
        let peer = api_agent("peer", "Peer", Access::Ask, "https://example.org/api", "m", None);
        assert!(!full_access_matches(&[agent.clone(), peer.clone()], "peer", &pid, &config));
        assert!(check(&[agent, peer]));
    }

    #[test]
    fn readiness_requires_the_exact_endpoint_resolved_for_consent() {
        let preset = &PRESET_TARGETS[0];
        let saved = [
            api_agent("tested", "Tested", Access::Full, "https://API.OPENAI.COM/other/", preset.model, Some(preset.key_name)),
            api_agent("peer", "Peer", Access::Full, preset.base_url, preset.model, Some(preset.key_name)),
        ];
        let tested = QualRecord {
            provider_id: preset.key_name.into(),
            origin: "https://api.openai.com".into(),
            route: preset.route_str.into(),
            model: preset.model.into(),
            adapter_version: adapter_version_for(preset.route_str),
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "https://api.openai.com/other".into(),
            verified_at: 100,
            vision: false,
        };
        // Even a duplicate record must not make the picker prefer a different
        // endpoint than the one the host will actually resolve.
        let duplicate = QualRecord { base_url: preset.base_url.into(), ..tested.clone() };
        let (agents, targets) = load_driver_agents(&saved, &[tested, duplicate], |k| k == preset.key_name);
        assert_eq!(agents[0].profile_id, agents[1].profile_id);
        assert_eq!(agents[0].level, "supervised");
        assert_eq!(agents[1].level, "none");
        assert!(agents[1].qualifiable);
        assert_eq!(targets[0].qualified, "supervised");
        assert_eq!(targets[1].qualified, "none");
        assert_eq!(targets[2].id, preset.id);
        assert_eq!(targets[2].qualified, "none");
    }

    #[test]
    fn fnv1a_and_legacy_color_match_identicon_ts() {
        assert_eq!(fnv1a_32(""), 0x811c_9dc5);
        assert_eq!(fnv1a_32("venice"), 0x44e2_b0a5);
        let (seed, color) = legacy_appearance("venice");
        assert_eq!(seed, "venice");
        assert_eq!(color, AGENT_COLORS[(fnv1a_32("venice") as usize) % AGENT_COLORS.len()]);
    }

    #[test]
    fn maps_saved_agents_full_access_and_qualifications_without_leaking_keys() {
        let venice = api_agent("venice", "Venice", Access::Ask, "https://api.venice.ai/api/v1", "deepseek-v4", Some("VENICE_API_KEY"));
        let negron = cli_agent("negron", "Negron", AgentTool::Gemini, Some("Gemini 4 Neon"), Access::Full);
        let mut media_bot = api_agent("img", "Painter", Access::Full, "https://api.example/v1", "flux", Some("IMG_KEY"));
        media_bot.media = Some(MediaSettings::default());
        let scripted: ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "script",
            "display_name": "Test",
            "backend": { "kind": "scripted", "lines": [] },
            "persona": "",
            "access": "full",
        }))
        .unwrap();

        let pid = profile_id("VENICE_API_KEY", "https://api.venice.ai", "chat_completions", "deepseek-v4");
        let qual = QualRecord {
            provider_id: "VENICE_API_KEY".into(),
            origin: "https://api.venice.ai".into(),
            route: "chat_completions".into(),
            model: "deepseek-v4".into(),
            adapter_version: ADAPTER_VERSION,
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "https://api.venice.ai/api/v1".into(),
            verified_at: 100,
            vision: false,
        };

        let (agents, targets) = load_driver_agents(
            &[venice, negron, media_bot, scripted],
            &[qual],
            |k| matches!(k, "VENICE_API_KEY" | "OPENAI_API_KEY"),
        );

        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].id, "venice");
        assert!(!agents[0].full_access);
        assert_eq!(agents[0].color, "#eb2438");
        assert_eq!(agents[0].profile_id.as_deref(), Some(pid.as_str()));
        assert_eq!(agents[0].level, "supervised");
        assert!(agents[0].qualifiable);

        assert_eq!(agents[1].id, "negron");
        assert!(agents[1].full_access);
        assert_eq!(agents[1].model, "Gemini 4 Neon");
        let negron_pid = profile_id("", "subscription://gemini", "subscription", "Gemini 4 Neon");
        assert_eq!(agents[1].profile_id.as_deref(), Some(negron_pid.as_str()));
        assert_eq!(agents[1].level, "none");
        assert!(agents[1].qualifiable);

        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].id, "agent:venice");
        assert_eq!(targets[0].qualified, "supervised");
        assert_eq!(targets[1].id, "agent:negron");
        assert_eq!(targets[1].qualified, "none");
        assert_eq!(targets[2].id, "preset:openai:gpt-4o-mini");
        assert_eq!(targets[2].qualified, "none");

        let serialized = serde_json::to_string(&(&agents, &targets)).unwrap();
        assert!(!serialized.contains("VENICE_API_KEY"));
        assert!(!serialized.contains("OPENAI_API_KEY"));
    }

    #[test]
    fn resolve_qual_target_enforces_https_or_loopback_and_keys() {
        let plain_remote = api_agent("bad", "Bad", Access::Ask, "http://remote.example/v1", "m", None);
        let loopback = api_agent("local", "Local", Access::Ask, "http://127.0.0.1:11434/v1", "qwen", None);
        let openai = api_agent("oa", "OpenAI", Access::Full, "https://api.openai.com/v1", "gpt-4o", Some("OPENAI_API_KEY"));
        let saved = vec![plain_remote, loopback, openai];

        assert!(resolve_qual_target("agent:bad", &saved, |_| true).is_none());
        let (loc_cfg, loc_route) = resolve_qual_target("agent:local", &saved, |_| false).unwrap();
        assert_eq!(loc_route, "chat_completions");
        assert_eq!(loc_cfg.key_name, None);

        assert!(resolve_qual_target("agent:oa", &saved, |_| false).is_none());
        let (oa_cfg, oa_route) = resolve_qual_target("agent:oa", &saved, |k| k == "OPENAI_API_KEY").unwrap();
        assert_eq!(oa_route, "responses");
        assert_eq!(oa_cfg.route, Route::Responses);

        let (pre_cfg, pre_route) = resolve_qual_target("preset:gemini:gemini-2.5-flash", &saved, |k| k == "GEMINI_API_KEY").unwrap();
        assert_eq!(pre_route, "chat_completions");
        assert_eq!(pre_cfg.key_name.as_deref(), Some("GEMINI_API_KEY"));
        assert!(resolve_qual_target("preset:unknown", &saved, |_| true).is_none());
    }

    #[test]
    fn trims_whitespace_in_api_key_env_consistently() {
        let padded = api_agent(
            "venice",
            "Venice",
            Access::Ask,
            "https://api.venice.ai/api/v1",
            "deepseek-v4",
            Some("  VENICE_API_KEY \t"),
        );
        let expected_pid = profile_id(
            "VENICE_API_KEY",
            "https://api.venice.ai",
            "chat_completions",
            "deepseek-v4",
        );
        let qual = QualRecord {
            provider_id: "VENICE_API_KEY".into(),
            origin: "https://api.venice.ai".into(),
            route: "chat_completions".into(),
            model: "deepseek-v4".into(),
            adapter_version: ADAPTER_VERSION,
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "https://api.venice.ai/api/v1".into(),
            verified_at: 100,
            vision: false,
        };

        let (agents, targets) = load_driver_agents(&[padded.clone()], &[qual], |k| k == "VENICE_API_KEY");
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].profile_id.as_deref(), Some(expected_pid.as_str()));
        assert_eq!(agents[0].level, "supervised");
        assert!(agents[0].qualifiable);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].qualified, "supervised");

        let (cfg, _) = resolve_qual_target("agent:venice", &[padded], |k| k == "VENICE_API_KEY").unwrap();
        assert_eq!(cfg.key_name.as_deref(), Some("VENICE_API_KEY"));
    }

    #[test]
    fn all_subscription_tools_with_concrete_models_are_qualifiable_and_resolve() {
        let saved = vec![
            cli_agent("claude", "Claude", AgentTool::ClaudeCode, Some("claude-sonnet-4-5"), Access::Full),
            cli_agent("codex", "Codex", AgentTool::Codex, Some("gpt-5.3-codex"), Access::Ask),
            cli_agent("gemini", "Gemini", AgentTool::Gemini, Some("gemini-2.5-pro"), Access::Full),
            cli_agent("grok", "Grok", AgentTool::Grok, Some("grok-4"), Access::Ask),
            cli_agent("muse", "Muse", AgentTool::Muse, Some("muse-spark"), Access::Full),
        ];

        let (agents, targets) = load_driver_agents(&saved, &[], |_| false);
        assert_eq!(agents.len(), 5);
        assert_eq!(targets.len(), 5);
        for (agent, target) in agents.iter().zip(targets.iter()) {
            assert!(agent.profile_id.is_some());
            assert!(agent.qualifiable);
            assert_eq!(target.id, format!("agent:{}", agent.id));
            let (cfg, route_str) = resolve_qual_target(&target.id, &saved, |_| false).unwrap();
            assert_eq!(cfg.route, Route::Subscription);
            assert_eq!(route_str, "subscription");
            assert_eq!(cfg.key_name, None);
            assert!(cfg.base_url.starts_with("subscription://"));
            assert!(!cfg.model.is_empty());
            assert!(!cfg.model.eq_ignore_ascii_case("default"));
        }
    }

    #[test]
    fn subscription_without_concrete_model_or_default_is_refused() {
        let saved = vec![
            cli_agent("none", "NoModel", AgentTool::Gemini, None, Access::Full),
            cli_agent("empty", "EmptyModel", AgentTool::Codex, Some("   "), Access::Full),
            cli_agent("default", "DefaultModel", AgentTool::ClaudeCode, Some("default"), Access::Full),
            cli_agent("upper", "UpperDefault", AgentTool::Grok, Some("DEFAULT"), Access::Full),
        ];
        // Even if a stale qualification record exists for literal "default", it must not authorize.
        let stale_default_qual = QualRecord {
            provider_id: "".into(),
            origin: "subscription://claude_code".into(),
            route: "subscription".into(),
            model: "default".into(),
            adapter_version: adapter_version_for("subscription"),
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "subscription://claude_code".into(),
            verified_at: 100,
            vision: false,
        };

        let (agents, targets) = load_driver_agents(&saved, &[stale_default_qual], |_| false);
        assert_eq!(agents.len(), 4);
        assert!(targets.is_empty());
        for agent in &agents {
            assert_eq!(agent.profile_id, None);
            assert_eq!(agent.level, "none");
            assert!(!agent.qualifiable);
            assert!(resolve_qual_target(&format!("agent:{}", agent.id), &saved, |_| false).is_none());
        }
    }

    #[test]
    fn changing_subscription_model_does_not_inherit_old_qualification() {
        let qual_model_a = QualRecord {
            provider_id: "".into(),
            origin: "subscription://codex".into(),
            route: "subscription".into(),
            model: "model-a".into(),
            adapter_version: adapter_version_for("subscription"),
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "subscription://codex".into(),
            verified_at: 100,
            vision: false,
        };

        let agent_a = vec![cli_agent("codex", "Codex", AgentTool::Codex, Some("model-a"), Access::Full)];
        let (agents_a, targets_a) = load_driver_agents(&agent_a, &[qual_model_a.clone()], |_| false);
        assert_eq!(agents_a[0].level, "supervised");
        assert_eq!(targets_a[0].qualified, "supervised");

        // Provider default changes to model-b (or agent switches to model-b / None / "default").
        let agent_b = vec![cli_agent("codex", "Codex", AgentTool::Codex, Some("model-b"), Access::Full)];
        let (agents_b, targets_b) = load_driver_agents(&agent_b, &[qual_model_a.clone()], |_| false);
        assert_eq!(agents_b[0].level, "none");
        assert_eq!(targets_b[0].qualified, "none");
        assert_ne!(agents_b[0].profile_id, agents_a[0].profile_id);

        let agent_none = vec![cli_agent("codex", "Codex", AgentTool::Codex, None, Access::Full)];
        let (agents_none, targets_none) = load_driver_agents(&agent_none, &[qual_model_a], |_| false);
        assert_eq!(agents_none[0].profile_id, None);
        assert_eq!(agents_none[0].level, "none");
        assert!(!agents_none[0].qualifiable);
        assert_eq!(agents_none[0].route.as_deref(), Some("subscription"));
        assert!(targets_none.is_empty());
    }

    #[test]
    fn overlong_or_unsupported_subscription_model_ids_are_rejected_not_truncated() {
        let prefix = "m".repeat(80);
        let id_a = format!("{prefix}-alpha");
        let id_b = format!("{prefix}-beta");
        let saved = vec![
            cli_agent("long-a", "LongA", AgentTool::Codex, Some(&id_a), Access::Full),
            cli_agent("long-b", "LongB", AgentTool::Codex, Some(&id_b), Access::Full),
            cli_agent("ctrl-tab", "CtrlTab", AgentTool::ClaudeCode, Some("model\twith\ttab"), Access::Full),
            cli_agent("ctrl", "Ctrl", AgentTool::Gemini, Some("model\nname"), Access::Full),
        ];
        // Even if a qualification record existed for the 80-char prefix, neither overlong ID may match it.
        let prefix_qual = QualRecord {
            provider_id: "".into(),
            origin: "subscription://codex".into(),
            route: "subscription".into(),
            model: prefix,
            adapter_version: adapter_version_for("subscription"),
            schema_version: SCHEMA_VERSION,
            level: "supervised".into(),
            base_url: "subscription://codex".into(),
            verified_at: 100,
            vision: false,
        };
        let (agents, targets) = load_driver_agents(&saved, &[prefix_qual], |_| false);
        assert!(targets.is_empty());
        for agent in &agents {
            assert_eq!(agent.profile_id, None);
            assert_eq!(agent.level, "none");
            assert!(!agent.qualifiable);
            assert_eq!(agent.route.as_deref(), Some("subscription"));
            assert!(resolve_qual_target(&format!("agent:{}", agent.id), &saved, |_| false).is_none());
        }
    }
}
