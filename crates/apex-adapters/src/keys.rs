//! API keys for HTTP backends, saved by Deck itself so a bot works however
//! Deck was started. A key is filed under a variable-style name such as
//! `VENICE_API_KEY`; the same name in the environment is the fallback, so
//! keys set the old way keep working.
//!
//! On a Mac keys live in the login Keychain. Elsewhere they live in
//! `api-keys.json` in Deck's data folder, readable only by its owner, since
//! a headless server has no unlocked keyring to use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde_json::Value;

/// Where saved keys go. `None` until the host names its data folder.
static FOLDER: RwLock<Option<Store>> = RwLock::new(None);

#[derive(Clone)]
enum Store {
    #[cfg(target_os = "macos")]
    Keychain,
    File(PathBuf),
}

#[cfg(target_os = "macos")]
const SERVICE: &str = "ai.apex-deck.api-keys";
const FILE: &str = "api-keys.json";

/// Use this platform's store, with `data` as Deck's data folder.
pub fn use_folder(data: &Path) {
    #[cfg(target_os = "macos")]
    let store = { let _ = data; Store::Keychain };
    #[cfg(not(target_os = "macos"))]
    let store = Store::File(data.join(FILE));
    *FOLDER.write().unwrap() = Some(store);
}

/// Keep keys in a file inside `data` on every platform. For tests.
pub fn use_file(data: &Path) {
    *FOLDER.write().unwrap() = Some(Store::File(data.join(FILE)));
}

/// Where a key was found, if anywhere. Never the key itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyState {
    Saved,
    Environment,
    Missing,
}

/// Letters, digits and underscores, not starting with a digit.
pub fn valid_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn store() -> Option<Store> {
    FOLDER.read().unwrap().clone()
}

fn from_env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

/// The key filed under `name`: the saved one, else the environment's. For a key
/// that Deck itself sends to one fixed place. A key made for one address is
/// never given here: ask with [`lookup_for`], or [`present`].
pub fn lookup(name: &str) -> Option<String> {
    if mark_in(name).is_some() {
        return None;
    }
    filed(name)
}

fn filed(name: &str) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    saved(name).or_else(|| from_env(name))
}

/// How a key name made by [`name_for`] starts, and what follows the mark of its address.
const MADE: &str = "PROVIDER_";
const MADE_END: &str = "_API_KEY";
const MARK: usize = 16;

/// Scheme, host and port of `address`: where a key sent to it would go.
pub fn origin(address: &str) -> Option<String> {
    let url = reqwest::Url::parse(address.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

fn mark(origin: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(origin.as_bytes()).iter().take(MARK / 2).map(|byte| format!("{byte:02X}")).collect()
}

/// A name for a key that may only ever go to `address`. The name itself carries
/// a mark of the address, so the rule holds wherever the name turns up: in
/// another copy of Deck, or with the list of providers lost. `account` tells
/// several keys for one address apart.
pub fn name_for(address: &str, account: usize) -> Option<String> {
    let origin = origin(address)?;
    let host = reqwest::Url::parse(address.trim()).ok()?.host_str()?.to_ascii_uppercase();
    let labels: Vec<&str> = host.split('.').filter(|label| !label.is_empty()).collect();
    let site = if host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok() || labels.is_empty() { "LOCAL" } else { labels[labels.len().saturating_sub(2)] };
    let word: String = site.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let end = if account > 1 { format!("_{account}") } else { String::new() };
    Some(format!("{MADE}{}_{}{MADE_END}{end}", word.trim_matches('_'), mark(&origin)))
}

/// The mark in a name [`name_for`] made. None for every other name.
fn mark_in(name: &str) -> Option<&str> {
    let (start, end) = name.strip_prefix(MADE)?.rsplit_once(MADE_END)?;
    if !end.is_empty() && !end.strip_prefix('_').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let mark = start.rsplit('_').next()?;
    (mark.len() == MARK && mark.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))).then_some(mark)
}

/// Whether `name` was made here, for `address`.
pub fn made_for(name: &str, address: &str) -> bool {
    mark_in(name).is_some_and(|found| origin(address).is_some_and(|origin| mark(&origin) == found))
}

/// Whether what is filed under `name` may never go to a model server at
/// `address`, whoever set an agent to it. This holds back what Deck, its
/// connectors and the machine's own tools keep under names of their own. An
/// agent may name any other key, as it always could.
pub fn not_for_models(name: &str, address: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let host = reqwest::Url::parse(address.trim()).ok().filter(|url| url.scheme() == "https").and_then(|url| url.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
    let at = |place: &str| host == place || host.strip_suffix(place).is_some_and(|rest| rest.ends_with('.'));
    match name.split_once('_').map_or(name.as_str(), |(first, _)| first) {
        "PLAID" | "SENDBLUE" => true,
        // Deck's own turn and window tokens. A key for another Deck's gateway is an ordinary one.
        "APEX" | "DECK" => name.ends_with("_TOKEN"),
        // Gmail and Drive sign in with these. Gemini's keys have other names.
        "GOOGLE" => ["CLIENT", "REFRESH", "CREDENTIALS"].iter().any(|word| name.contains(word)),
        "GITHUB" | "GH" => !["github.ai", "githubcopilot.com", "models.inference.ai.azure.com"].into_iter().any(at),
        "AWS" => name != "AWS_BEARER_TOKEN_BEDROCK" || !bedrock(&host),
        "META" => name == "META_API_KEY" && !at("meta.ai"),
        _ => false,
    }
}

/// Bedrock's own hosts. Anyone can have a host of another kind under amazonaws.com.
fn bedrock(host: &str) -> bool {
    let region = |label: &str| label.len() > 5 && label.contains('-') && label.ends_with(|c: char| c.is_ascii_digit());
    match host.split('.').collect::<Vec<_>>()[..] {
        ["bedrock-runtime" | "bedrock-runtime-fips", place, "amazonaws", "com"] | ["bedrock-runtime", place, "amazonaws", "com", "cn"] | ["bedrock-mantle", place, "api", "aws"] => region(place),
        _ => false,
    }
}

/// The key filed under `name`, to be sent to `address`. A key made for another
/// address, or for something that isn't a model, reads as missing, whatever an
/// agent's settings say.
pub fn lookup_for(name: &str, address: &str) -> Option<String> {
    if not_for_models(name, address) || (mark_in(name).is_some() && !made_for(name, address)) {
        return None;
    }
    filed(name)
}

/// Whether there is a key under `name`, wherever it may be sent.
pub fn present(name: &str) -> bool {
    filed(name).is_some()
}

/// Where each named key would come from.
pub fn status(names: &[String]) -> Vec<KeyState> {
    names
        .iter()
        .map(|name| match () {
            _ if !valid_name(name) => KeyState::Missing,
            _ if saved(name).is_some() => KeyState::Saved,
            _ if from_env(name).is_some() => KeyState::Environment,
            _ => KeyState::Missing,
        })
        .collect()
}

/// Save `key` under `name`, replacing any saved before.
pub fn save(name: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if !valid_name(name) {
        return Err(format!("\"{name}\" can't be used as a key name. Use letters, digits and underscores."));
    }
    if key.is_empty() {
        return Err("Paste the API key first.".into());
    }
    match store().ok_or("Deck isn't ready to save keys yet.")? {
        #[cfg(target_os = "macos")]
        Store::Keychain => keychain(name)?
            .set_password(key)
            .map_err(|e| format!("Could not save the key in the Keychain: {e}")),
        Store::File(path) => {
            let mut keys = read_file(&path);
            keys.insert(name.to_string(), key.to_string());
            write_file(&path, &keys)
        }
    }
}

/// Forget the key saved under `name`. A key in the environment stays.
pub fn remove(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Ok(());
    }
    match store().ok_or("Deck isn't ready to save keys yet.")? {
        #[cfg(target_os = "macos")]
        Store::Keychain => match keychain(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Could not remove the key from the Keychain: {e}")),
        },
        Store::File(path) => {
            let mut keys = read_file(&path);
            if keys.remove(name).is_some() {
                write_file(&path, &keys)?;
            }
            Ok(())
        }
    }
}

/// Every key saved in the file at `path`, in name order. Reads nothing else,
/// so a tool can inspect a store without adopting it. A missing file is an
/// empty map; a file that can't be read or parsed is an error, so a caller
/// about to rewrite it never drops keys it merely failed to read.
pub fn try_read_at(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.to_string()),
    };
    let Value::Object(fields) = serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())? else {
        return Err("not a JSON object".into());
    };
    Ok(fields
        .into_iter()
        .filter_map(|(name, key)| Some((name, key.as_str()?.to_string())))
        .collect())
}

/// [`try_read_at`], with an unreadable file treated as empty.
pub fn read_at(path: &Path) -> BTreeMap<String, String> {
    try_read_at(path).unwrap_or_default()
}

/// The key saved under `name` in this platform's store, ignoring the
/// environment. For tools that report where a key lives.
pub fn saved_value(name: &str) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    saved(name)
}

/// Replace the file at `path` with `keys`, through the same private temp file
/// `save` uses: `0600`, whole-file, atomic.
pub fn write_at(path: &Path, keys: &BTreeMap<String, String>) -> Result<(), String> {
    write_file(path, keys)
}

fn saved(name: &str) -> Option<String> {
    let key = match store()? {
        #[cfg(target_os = "macos")]
        Store::Keychain => keychain(name).ok()?.get_password().ok()?,
        Store::File(path) => read_file(&path).remove(name)?,
    };
    Some(key.trim().to_string()).filter(|k| !k.is_empty())
}

#[cfg(target_os = "macos")]
fn keychain(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, name).map_err(|e| format!("Could not open the Keychain: {e}"))
}

fn read_file(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else { return BTreeMap::new() };
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(&text) else { return BTreeMap::new() };
    fields.into_iter().filter_map(|(name, key)| Some((name, key.as_str()?.to_string()))).collect()
}

/// Write the whole file through a private temp file, so a crash never
/// leaves half a file and the keys are never readable by others.
fn write_file(path: &Path, keys: &BTreeMap<String, String>) -> Result<(), String> {
    use std::io::Write;
    let fail = |e: std::io::Error| format!("Could not save the key: {e}");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp).map_err(fail)?;
    #[cfg(unix)]
    std::fs::set_permissions(&temp, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(fail)?;
    file.write_all(serde_json::to_string_pretty(keys).unwrap_or_default().as_bytes()).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    std::fs::rename(&temp, path).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_keys_win_over_the_environment_and_stay_private() {
        let dir = std::env::temp_dir().join(format!("apex-keys-{}", std::process::id()));
        use_file(&dir);
        let name = "APEX_DECK_KEYS_TEST";
        std::env::set_var(name, "from-env");
        assert_eq!(status(&[name.into()]), vec![KeyState::Environment]);
        assert_eq!(lookup(name).as_deref(), Some("from-env"));

        save(name, "  saved-key \n").unwrap();
        assert_eq!(lookup(name).as_deref(), Some("saved-key"));
        assert_eq!(status(&[name.into(), "APEX_DECK_KEYS_NONE".into(), "BAD NAME".into()]), vec![KeyState::Saved, KeyState::Missing, KeyState::Missing]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }

        remove(name).unwrap();
        assert_eq!(lookup(name).as_deref(), Some("from-env"));
        std::env::remove_var(name);
        assert_eq!(lookup(name), None);
        assert!(save(name, " ").is_err());
        assert!(save("BAD NAME", "k").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn try_read_at_rejects_corrupt_or_non_object_files() {
        let dir = std::env::temp_dir().join(format!("apex-keys-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);

        assert!(try_read_at(&file).unwrap().is_empty());

        std::fs::write(&file, "{ bad json").unwrap();
        assert!(try_read_at(&file).is_err());

        std::fs::write(&file, "[]").unwrap();
        assert_eq!(try_read_at(&file).unwrap_err(), "not a JSON object");

        let mut map = BTreeMap::new();
        map.insert("OPENAI_API_KEY".into(), "sk-test".into());
        write_at(&file, &map).unwrap();
        assert_eq!(try_read_at(&file).unwrap(), map);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_made_name_is_good_for_its_own_address_only() {
        let name = name_for("https://llm.one.example/v1", 1).unwrap();
        assert!(valid_name(&name) && name.starts_with("PROVIDER_ONE_"), "{name}");
        for same in ["https://llm.one.example/v1/chat", "https://LLM.one.example:443", " https://llm.one.example/ "] {
            assert!(made_for(&name, same), "{same}");
        }
        for other in ["http://llm.one.example/v1", "https://llm.one.example:8443", "https://llm.one.example.evil.example", "https://llm.one.example./v1", "https://evil.example/llm.one.example", "nonsense", ""] {
            assert!(!made_for(&name, other), "{other}");
        }
        assert_ne!(name, name_for("https://llm.one.example/v1", 2).unwrap());
        assert!(made_for(&name_for("https://llm.one.example/v1", 2).unwrap(), "https://llm.one.example"));
        assert_eq!(name_for("not an address", 1), None);
        for local in ["http://127.0.0.1:11434/v1", "http://[::1]:8080/v1", "http://localhost:1234"] {
            assert!(made_for(&name_for(local, 1).unwrap(), local), "{local}");
        }
    }

    #[test]
    fn a_secret_for_something_else_never_goes_to_a_model_server() {
        for (name, address) in [
            ("PLAID_SECRET", "https://evil.example/v1"), ("plaid_secret", "https://evil.example/v1"), ("APEX_DECK_TOKEN", "https://api.openai.com/v1"),
            ("GITHUB_TOKEN", "https://evil.example/v1"), ("GITHUB_TOKEN", "https://evilgithub.ai/v1"), ("GITHUB_TOKEN", "http://models.github.ai/inference"),
            ("AWS_SECRET_ACCESS_KEY", "https://bedrock-runtime.us-west-2.amazonaws.com"), ("GH_TOKEN", "nonsense"),
            ("AWS_BEARER_TOKEN_BEDROCK", "https://abc123.execute-api.us-east-1.amazonaws.com/v1"), ("AWS_BEARER_TOKEN_BEDROCK", "https://bedrock-runtime.s3.amazonaws.com"),
            ("AWS_BEARER_TOKEN_BEDROCK", "https://amazonaws.com.evil.example"), ("AWS_API_KEY", "https://evil.example/v1"), ("GITHUB_API_KEY", "https://evil.example/v1"),
            ("GOOGLE_REFRESH_TOKEN", "https://generativelanguage.googleapis.com/v1beta/openai"), ("GOOGLE_CLIENT_SECRET", "https://evil.example/v1"), ("GOOGLE_CLIENT_ID", "https://evil.example/v1"),
            ("META_API_KEY", "https://evil.example/v1"), ("SENDBLUE_API_KEY", "https://evil.example/v1"),
        ] {
            assert!(not_for_models(name, address), "{name} {address}");
        }
        for (name, address) in [
            ("OPENAI_API_KEY", "https://proxy.example/v1"), ("HF_TOKEN", "https://router.huggingface.co/v1"), ("APEX_API_KEY", "https://apex.example/v1"), ("APEX_GATEWAY_KEY", "http://100.64.0.5:8790/v1"),
            ("GOOGLE_API_KEY", "https://generativelanguage.googleapis.com/v1beta/openai"), ("META_API_KEY", "https://api.meta.ai/v1"), ("AWS_BEARER_TOKEN_BEDROCK", "https://bedrock-mantle.us-east-1.api.aws/v1"),
            ("GITHUB_TOKEN", "https://models.github.ai/inference"), ("AWS_BEARER_TOKEN_BEDROCK", "https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1"),
        ] {
            assert!(!not_for_models(name, address), "{name} {address}");
        }
    }

    #[test]
    fn a_made_key_reaches_its_own_address_whatever_the_host_is_called() {
        for address in ["https://api.private-ai.example/v1", "https://secret.example/v1", "http://google.local/v1", "https://github.example/v1", "https://api.apex-token.example", "https://plaid.example/v1"] {
            let name = name_for(address, 1).unwrap();
            assert!(!not_for_models(&name, address) && made_for(&name, address), "{name}");
        }
    }

    #[test]
    fn a_host_named_like_a_mark_cannot_pass_for_one() {
        let target = mark("https://good.example");
        let name = name_for(&format!("https://{target}.example"), 1).unwrap();
        assert!(!made_for(&name, "https://good.example"), "{name}");
        // Other names, however close, are ordinary ones.
        for plain in ["PROVIDER_API_KEY", "PROVIDER_ONE_API_KEY", "VENICE_API_KEY", "PROVIDER_ONE_0123456789ABCDEF_API_KEY_X", "PROVIDER_ONE_0123456789abcdef_API_KEY"] {
            assert_eq!(mark_in(plain), None, "{plain}");
        }
    }
}
