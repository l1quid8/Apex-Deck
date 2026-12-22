//! Machine-wide Git preferences saved in settings.json alongside the other
//! host settings. Currently holds one switch: whether Full-access agents are
//! told to open pull requests themselves (default off).

/// The settings key, saved with the other settings so every client sees it.
pub const SETTING: &str = "agentsOpenPullRequests";

/// Whether Full-access agents are told to open pull requests themselves.
/// Missing, null, or non-boolean values fall back to `false` (off).
pub fn agents_open_pull_requests(settings: Option<&serde_json::Value>) -> bool {
    settings
        .and_then(|s| s.get(SETTING))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_to_off() {
        assert!(!agents_open_pull_requests(None));
        assert!(!agents_open_pull_requests(Some(&json!({}))));
        assert!(!agents_open_pull_requests(Some(&json!({ SETTING: null }))));
        assert!(!agents_open_pull_requests(Some(&json!({ SETTING: "true" }))));
        assert!(!agents_open_pull_requests(Some(&json!({ SETTING: false }))));
        assert!(agents_open_pull_requests(Some(&json!({ SETTING: true }))));
    }
}
