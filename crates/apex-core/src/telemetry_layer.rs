//! Emoji Telemetry & Simplification: a native Deck layer added to a bot's
//! instructions after its persona, so it never spends the persona's budget.
//!
//! One machine-wide mode, saved in settings.json as `telemetryLayerMode`
//! (`"off"`, `"minimal"` or `"full"`), mirrors the reply-suggestions setting:
//! the Host reads it, every client draws it, and each turn's batch carries it.
//! Anything missing or unknown reads as Off, so older settings files keep
//! producing byte-for-byte the same instructions.

use serde::{Deserialize, Serialize};

/// The settings key, saved with the other settings so every client sees it.
pub const SETTING: &str = "telemetryLayerMode";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryLayerMode {
    #[default]
    Off,
    Minimal,
    Full,
}

impl TelemetryLayerMode {
    /// The saved mode; missing, null or unknown values fall back to Off.
    pub fn from_settings(settings: Option<&serde_json::Value>) -> Self {
        settings
            .and_then(|s| s.get(SETTING))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Full => "full",
        }
    }

    /// For lock-free state shared across threads.
    pub fn code(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Minimal => 1,
            Self::Full => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Minimal,
            2 => Self::Full,
            _ => Self::Off,
        }
    }
}

pub const MINIMAL_TELEMETRY_PROMPT: &str = "[APEX DECK NATIVE LAYER: TELEMETRY & SIMPLIFICATION — MINIMAL]
- Simplification: Lead with the direct answer or action taken. Cut filler, repetition, and unnecessary verbosity while keeping full accuracy.
- Emoji Telemetry: Use concise status emojis to make progress and state scannable (🟢 on track · 🟡 warning · 🔴 blocked/fail · ✅ done · ⏳ pending · 📦 deferred · ⚡ speed/efficiency). You may adapt contextually.
- Persona Precedence: If your agent persona defines its own required opening format, progress bar, or emoji limits, follow your persona first and use this layer only to fill gaps.
- Output Safety: NEVER place emojis inside fenced code blocks, inline code, diffs, CLI commands, file paths, URLs, JSON/YAML/SQL/XML payloads, or structured tool-call arguments.";

pub const FULL_TELEMETRY_PROMPT: &str = "[APEX DECK NATIVE LAYER: TELEMETRY & SIMPLIFICATION — FULL]

## Response Simplification
Execute tasks efficiently with maximum response simplification. Eliminate verbosity, filler words, and redundant explanations. Lead with the direct answer or action taken and stay scannable while keeping full accuracy.

## Dynamic Emoji Tracking & Autonomy
Incorporate a rich variety of emojis across responses, status updates, progress reports, and execution logs. You have full autonomy to select, combine, and apply emojis organically based on task context, domain nuance, and real-time execution state.

## Emoji Matrix
- Startup & Scope: 🚀 launch · 🌟 boot · 🧭 scope · ⚙️ init · 🔌 tools
- Progress & Health: 🟢 on track · 🟡 warning · 🔴 blocked/fail · 🔵 info · 🟣 active subtask · 🟠 waiting · ✅ done · ⚠️ caution · ❌ failed
- Workflow & Queue: ⏳ pending · 🔄 active loop · 🔁 retry · 📉 burndown · 📊 workload · 📋 backlog · 🧱 dependency
- Leftovers & Resources: 📦 deferred/edge cases · 🗃️ archived/skipped · 🗂️ categorized · 🗑️ purged · 🧰 resources · 💾 cached state
- Efficiency & Quality: ⚡ speed · 🎯 precision · ⏱️ timing · 💡 optimization · 🔍 verification · 🛡️ safety/compliance
- Completion: ✨ milestone · 🏁 complete · 🎉 delivered · 🏆 peak efficiency · 💎 high-fidelity

## Guardrails (Mandatory)
1. Persona Precedence: If your agent persona specifies its own required opening format, progress bar, or strict emoji limits, follow your persona first and use this matrix only to fill gaps.
2. Output Safety: NEVER place emojis inside fenced code blocks, inline code, diffs, CLI commands, file paths, URLs, JSON/YAML/SQL/XML payloads, or structured tool-call arguments.";

/// The layer's text for a mode, or `None` when Off (nothing is added).
pub fn get_telemetry_layer_prompt(mode: TelemetryLayerMode) -> Option<&'static str> {
    match mode {
        TelemetryLayerMode::Off => None,
        TelemetryLayerMode::Minimal => Some(MINIMAL_TELEMETRY_PROMPT),
        TelemetryLayerMode::Full => Some(FULL_TELEMETRY_PROMPT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn off_adds_nothing() {
        assert_eq!(get_telemetry_layer_prompt(TelemetryLayerMode::Off), None);
    }

    #[test]
    fn minimal_has_simplification_core_emojis_precedence_and_code_safety() {
        let text = get_telemetry_layer_prompt(TelemetryLayerMode::Minimal).unwrap();
        assert!(text.starts_with("[APEX DECK NATIVE LAYER: TELEMETRY & SIMPLIFICATION — MINIMAL]\n"));
        assert!(text.contains("- Simplification: Lead with the direct answer"));
        for emoji in ["🟢", "🟡", "🔴", "✅", "⏳", "📦", "⚡"] {
            assert!(text.contains(emoji), "{emoji}");
        }
        assert!(text.contains("- Persona Precedence:"));
        assert!(text.contains("NEVER place emojis inside fenced code blocks"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn full_has_all_six_categories_precedence_and_code_safety() {
        let text = get_telemetry_layer_prompt(TelemetryLayerMode::Full).unwrap();
        assert!(text.starts_with("[APEX DECK NATIVE LAYER: TELEMETRY & SIMPLIFICATION — FULL]\n\n## Response Simplification\n"));
        for category in ["- Startup & Scope:", "- Progress & Health:", "- Workflow & Queue:", "- Leftovers & Resources:", "- Efficiency & Quality:", "- Completion:"] {
            assert!(text.contains(category), "{category}");
        }
        assert!(text.contains("1. Persona Precedence:"));
        assert!(text.contains("2. Output Safety: NEVER place emojis inside fenced code blocks"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn multibyte_and_variation_selector_emojis_survive_json() {
        let full = FULL_TELEMETRY_PROMPT;
        for emoji in ["🚀", "🛡️", "🗃️", "⚙️"] {
            assert!(full.contains(emoji), "{emoji}");
        }
        // 🛡️ is U+1F6E1 then U+FE0F: four UTF-8 bytes plus three.
        assert_eq!("🛡️".as_bytes(), [0xF0, 0x9F, 0x9B, 0xA1, 0xEF, 0xB8, 0x8F]);
        let encoded = serde_json::to_string(&json!({ "prompt": full })).unwrap();
        let decoded: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded["prompt"].as_str().unwrap(), full);
        let bytes = serde_json::to_vec(&json!({ "prompt": full })).unwrap();
        let back: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back["prompt"].as_str().unwrap().as_bytes(), full.as_bytes());
    }

    fn saved(value: serde_json::Value) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        map.insert(SETTING.into(), value);
        serde_json::Value::Object(map)
    }

    #[test]
    fn legacy_null_and_unknown_settings_read_as_off() {
        assert_eq!(TelemetryLayerMode::from_settings(None), TelemetryLayerMode::Off);
        assert_eq!(TelemetryLayerMode::from_settings(Some(&json!({ "replySuggestions": "next_steps" }))), TelemetryLayerMode::Off);
        assert_eq!(TelemetryLayerMode::from_settings(Some(&saved(json!(null)))), TelemetryLayerMode::Off);
        assert_eq!(TelemetryLayerMode::from_settings(Some(&saved(json!("ultra")))), TelemetryLayerMode::Off);
        assert_eq!(TelemetryLayerMode::from_settings(Some(&saved(json!("full")))), TelemetryLayerMode::Full);
        assert_eq!(TelemetryLayerMode::from_settings(Some(&saved(json!("minimal")))), TelemetryLayerMode::Minimal);
    }

    #[test]
    fn a_command_with_an_invalid_mode_is_rejected() {
        assert!(serde_json::from_value::<TelemetryLayerMode>(json!("ultra")).is_err());
        assert!(serde_json::from_value::<TelemetryLayerMode>(json!("Full")).is_err());
        for mode in [TelemetryLayerMode::Off, TelemetryLayerMode::Minimal, TelemetryLayerMode::Full] {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(mode.as_str()));
            assert_eq!(TelemetryLayerMode::from_code(mode.code()), mode);
        }
    }
}
