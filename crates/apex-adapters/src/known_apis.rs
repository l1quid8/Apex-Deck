//! API providers Deck knows by address and key name. The gateway offers them, and
//! an assistant may use one once its key is saved on this machine.

/// Well-known OpenAI-compatible API providers checked against `apex_adapters::keys`.
pub struct KnownApiProvider {
    pub prefix: &'static str,
    pub base_url: &'static str,
    pub key_env: &'static str,
}

pub const KNOWN_API_PROVIDERS: &[KnownApiProvider] = &[
    KnownApiProvider {
        prefix: "openai",
        base_url: "https://api.openai.com/v1",
        key_env: "OPENAI_API_KEY",
    },
    KnownApiProvider {
        prefix: "openrouter",
        base_url: "https://openrouter.ai/api/v1",
        key_env: "OPENROUTER_API_KEY",
    },
    KnownApiProvider {
        prefix: "xai",
        base_url: "https://api.x.ai/v1",
        key_env: "XAI_API_KEY",
    },
    KnownApiProvider {
        prefix: "deepseek",
        base_url: "https://api.deepseek.com/v1",
        key_env: "DEEPSEEK_API_KEY",
    },
    KnownApiProvider {
        prefix: "venice",
        base_url: "https://api.venice.ai/api/v1",
        key_env: "VENICE_API_KEY",
    },
    KnownApiProvider {
        prefix: "groq",
        base_url: "https://api.groq.com/openai/v1",
        key_env: "GROQ_API_KEY",
    },
];

/// Ollama's own address, which needs no key.
pub const OLLAMA_BASE_URL: &str = "http://localhost:11434/v1";

/// Whether an assistant may use this address without an agent already saved for
/// it. The address and key name must match a known pair exactly, so a saved key
/// never goes anywhere but its own provider.
pub fn usable_without_agent(base_url: &str, key_env: Option<&str>) -> bool {
    match key_env {
        Some(name) => KNOWN_API_PROVIDERS.iter().any(|known| known.base_url == base_url && known.key_env == name),
        None => base_url == OLLAMA_BASE_URL,
    }
}

/// The address and key name behind the id the interface gives a provider it found
/// (`FOUND` in src/assistantRuntime.ts), for devices that may not name an address.
pub fn found(id: &str) -> Option<(&'static str, Option<&'static str>)> {
    let name = id.strip_prefix("assistant-provider-")?;
    if name == "ollama" {
        return Some((OLLAMA_BASE_URL, None));
    }
    KNOWN_API_PROVIDERS.iter().find(|known| known.key_env == name).map(|known| (known.base_url, Some(known.key_env)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_key_only_goes_to_its_own_provider() {
        assert!(usable_without_agent("https://api.deepseek.com/v1", Some("DEEPSEEK_API_KEY")));
        assert!(usable_without_agent(OLLAMA_BASE_URL, None));
        assert!(!usable_without_agent("https://evil.example/v1", Some("DEEPSEEK_API_KEY")));
        assert!(!usable_without_agent("https://api.openai.com/v1", Some("DEEPSEEK_API_KEY")));
        assert!(!usable_without_agent("https://api.openai.com/v1", None));
        assert!(!usable_without_agent("http://127.0.0.1:8/v1", None));
        assert_eq!(found("assistant-provider-VENICE_API_KEY"), Some(("https://api.venice.ai/api/v1", Some("VENICE_API_KEY"))));
        assert_eq!(found("assistant-provider-ollama"), Some((OLLAMA_BASE_URL, None)));
        assert_eq!(found("assistant-provider-PLAID_SECRET"), None);
        assert_eq!(found("VENICE_API_KEY"), None);
    }
}
