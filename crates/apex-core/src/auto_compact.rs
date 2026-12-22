//! Machine-wide auto-compaction preference and context-overflow detection.
//!
//! When enabled in Settings (`autoCompact`), Deck compacts conversation context
//! automatically if a model hits its context window limit mid-turn, then
//! retries instead of stopping early with a 400 / context overflow error.

/// The settings key, saved with the other machine settings so every client sees it.
pub const SETTING: &str = "autoCompact";

/// Whether automatic mid-turn context compaction is enabled.
/// Missing, null, or non-boolean values fall back to `false` (off).
pub fn auto_compact_enabled(settings: Option<&serde_json::Value>) -> bool {
    settings
        .and_then(|s| s.get(SETTING))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Whether a provider or CLI error indicates the prompt exceeded the model's
/// context window (and compacting the conversation may let the turn succeed).
pub fn is_context_overflow(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    if lower.contains("context_length_exceeded")
        || lower.contains("context_window_exceeded")
        || lower.contains("n_prompt_tokens")
        || lower.contains("configured context size")
        || lower.contains("maximum context length")
        || lower.contains("prompt is too long")
        || lower.contains("too many tokens")
        || lower.contains("input exceeds")
        || lower.contains("request too large for model")
        || lower.contains("exceeds the model's context")
        || lower.contains("exceeds the context")
        || lower.contains("context length is")
    {
        return true;
    }
    lower.contains("context window")
        && (lower.contains("exceed")
            || lower.contains("limit")
            || lower.contains("full")
            || lower.contains("too long")
            || lower.contains("too large"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_to_off() {
        assert!(!auto_compact_enabled(None));
        assert!(!auto_compact_enabled(Some(&json!({}))));
        assert!(!auto_compact_enabled(Some(&json!({ SETTING: null }))));
        assert!(!auto_compact_enabled(Some(&json!({ SETTING: "true" }))));
        assert!(!auto_compact_enabled(Some(&json!({ SETTING: false }))));
        assert!(auto_compact_enabled(Some(&json!({ SETTING: true }))));
    }

    #[test]
    fn recognizes_context_overflow_errors_across_providers() {
        assert!(is_context_overflow(
            r#"http://127.0.0.1:8000/v1/chat/completions returned 400 Bad Request: {"error":{"message":"Prompt has 131584 tokens, but the configured context size is 131072 tokens","type":"invalid_request_error","param":"messages","code":"context_length_exceeded","n_prompt_tokens":131584,"n_ctx":131072}}"#
        ));
        assert!(is_context_overflow("This model's maximum context length is 128000 tokens."));
        assert!(is_context_overflow("prompt is too long: 210000 tokens > 200000 maximum"));
        assert!(is_context_overflow("Error: context window limit reached"));
        assert!(is_context_overflow("input exceeds maximum allowed tokens"));
        assert!(is_context_overflow("too many tokens in prompt"));
        assert!(!is_context_overflow("400 Bad Request: invalid JSON body"));
        assert!(!is_context_overflow("401 Unauthorized: invalid api key"));
        assert!(!is_context_overflow("429 Too Many Requests: rate limit"));
    }
}
