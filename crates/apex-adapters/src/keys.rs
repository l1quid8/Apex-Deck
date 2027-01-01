//! API keys for HTTP backends, saved by Deck itself so a bot works however
//! Deck was started. A key is filed under a variable-style name such as
//! `VENICE_API_KEY`; the same name in the environment is the fallback, so
//! keys set the old way keep working.
//!
//! On a Mac keys live in the login Keychain. Elsewhere they live in
//! `api-keys.json` in Deck's data folder, readable only by its owner, since
//! a headless server has no unlocked keyring to use.
//!
//! Every change to that file holds a lock on `api-keys.json.lock`, across
//! processes, and swaps in a whole new file. A file that can't be read or
//! parsed is never written over.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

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
/// How long a change waits for another to finish.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// How often, and how far apart, a read or a swap that failed is tried.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_millis(20);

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
    save_all(&[(name, key)])
}

/// Save keys that belong together: all of them, or none.
pub fn save_all(keys: &[(&str, &str)]) -> Result<(), String> {
    let mut changes = Vec::new();
    for &(name, key) in keys {
        let key = key.trim();
        if !valid_name(name) {
            return Err(format!("\"{name}\" can't be used as a key name. Use letters, digits and underscores."));
        }
        if key.is_empty() {
            return Err("Paste the API key first.".into());
        }
        changes.push((name, Some(key)));
    }
    change(&changes)
}

/// Forget the key saved under `name`. A key in the environment stays.
pub fn remove(name: &str) -> Result<(), String> {
    remove_all(&[name])
}

/// Forget keys that belong together: all of them, or none.
pub fn remove_all(names: &[&str]) -> Result<(), String> {
    let changes: Vec<_> = names.iter().filter(|name| valid_name(name)).map(|&name| (name, None)).collect();
    if changes.is_empty() {
        return Ok(());
    }
    change(&changes)
}

/// Save (`Some`) or forget (`None`) each named key.
fn change(changes: &[(&str, Option<&str>)]) -> Result<(), String> {
    match store().ok_or("Deck isn't ready to save keys yet.")? {
        #[cfg(target_os = "macos")]
        Store::Keychain => all_or_back(changes, keychain_get, keychain_put),
        Store::File(path) => change_file(&path, changes),
    }
}

/// Make every change to the file at `path` in one write.
fn change_file(path: &Path, changes: &[(&str, Option<&str>)]) -> Result<(), String> {
    // With no file there is nothing to forget, and no reason to make a folder.
    if changes.iter().all(|(_, key)| key.is_none()) && matches!(path.try_exists(), Ok(false)) {
        return Ok(());
    }
    let file = lock_at(path)?;
    let mut keys = read_whole(path)?;
    let before = keys.clone();
    for &(name, key) in changes {
        match key {
            Some(key) => keys.insert(name.to_string(), key.to_string()),
            None => keys.remove(name),
        };
    }
    if keys == before {
        return Ok(());
    }
    file.write(&keys)
}

/// Make each change in turn, for a store that holds one key at a time. When one
/// fails, the keys changed before it are put back.
#[cfg(any(target_os = "macos", test))]
fn all_or_back(
    changes: &[(&str, Option<&str>)],
    get: impl Fn(&str) -> Result<Option<String>, String>,
    put: impl Fn(&str, Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    // A single change has nothing to put back, so the old key isn't asked for.
    let before = match changes.len() {
        0 | 1 => Vec::new(),
        _ => changes.iter().map(|(name, _)| get(name)).collect::<Result<Vec<_>, _>>()?,
    };
    for (at, &(name, key)) in changes.iter().enumerate() {
        if let Err(why) = put(name, key) {
            let stuck: Vec<&str> = (0..at).filter(|&i| put(changes[i].0, before[i].as_deref()).is_err()).map(|i| changes[i].0).collect();
            return Err(match stuck.is_empty() {
                true => why,
                false => format!("{why} The old {} could not be put back.", stuck.join(" and ")),
            });
        }
    }
    Ok(())
}

/// Where each named key would come from, and the key itself as [`lookup`] would
/// give it, all read at once. Unlike [`status`] and [`lookup`], a store that
/// can't be read is an error and not a missing key.
pub fn try_find(names: &[&str]) -> Result<Vec<(KeyState, Option<String>)>, String> {
    let mut file = None;
    names
        .iter()
        .map(|&name| {
            if !valid_name(name) {
                return Ok((KeyState::Missing, None));
            }
            let saved = match store() {
                None => None,
                #[cfg(target_os = "macos")]
                Some(Store::Keychain) => keychain_get(name)?,
                Some(Store::File(path)) => {
                    if file.is_none() {
                        file = Some(read_whole(&path)?);
                    }
                    file.as_ref().and_then(|keys| keys.get(name).cloned())
                }
            };
            let saved = saved.map(|key| key.trim().to_string()).filter(|key| !key.is_empty());
            let (state, key) = match (saved, from_env(name)) {
                (Some(key), _) => (KeyState::Saved, Some(key)),
                (None, Some(key)) => (KeyState::Environment, Some(key)),
                (None, None) => (KeyState::Missing, None),
            };
            Ok((state, key.filter(|_| mark_in(name).is_none())))
        })
        .collect()
}

/// [`status`], failing when the store can't be read.
pub fn try_status(names: &[String]) -> Result<Vec<KeyState>, String> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    Ok(try_find(&names)?.into_iter().map(|(state, _)| state).collect())
}

/// Every key saved in the file at `path`, in name order. Reads nothing else,
/// so a tool can inspect a store without adopting it. A missing file is an
/// empty map; a file that can't be read or parsed, or that holds an entry that
/// isn't text, is an error, so a caller about to rewrite it never drops keys it
/// merely failed to read.
pub fn try_read_at(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let Some(text) = read_text(path).map_err(|e| e.to_string())? else {
        return Ok(BTreeMap::new());
    };
    let Value::Object(fields) = serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())? else {
        return Err("not a JSON object".into());
    };
    fields
        .into_iter()
        .map(|(name, key)| match key {
            Value::String(key) => Ok((name, key)),
            _ => Err(format!("the entry \"{name}\" is not text")),
        })
        .collect()
}

/// [`try_read_at`], with the file named in the error.
fn read_whole(path: &Path) -> Result<BTreeMap<String, String>, String> {
    try_read_at(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

/// The text of the file at `path`, or None when there is no file. A failure that
/// may pass, such as another program holding the file, is tried again.
fn read_text(path: &Path) -> std::io::Result<Option<String>> {
    let mut tries = 1;
    loop {
        match std::fs::read_to_string(path) {
            Ok(text) => return Ok(Some(text)),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) if e.kind() == ErrorKind::InvalidData || tries >= TRIES => return Err(e),
            Err(_) => std::thread::sleep(PAUSE),
        }
        tries += 1;
    }
}

/// [`try_read_at`] for a lookup that only needs what can be read: an unreadable
/// file is empty, and an entry that isn't text is passed over.
pub fn read_at(path: &Path) -> BTreeMap<String, String> {
    let Ok(Some(text)) = read_text(path) else { return BTreeMap::new() };
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(&text) else { return BTreeMap::new() };
    fields.into_iter().filter_map(|(name, key)| Some((name, key.as_str()?.to_string()))).collect()
}

/// The key saved under `name` in this platform's store, ignoring the
/// environment. For tools that report where a key lives.
pub fn saved_value(name: &str) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    saved(name)
}

/// The right to change the key file at one path. No other change, in this
/// process or another, happens until it is dropped.
pub struct Locked {
    path: PathBuf,
    _lock: File,
}

impl Locked {
    /// Replace the file with `keys`: `0600`, whole-file, atomic.
    pub fn write(&self, keys: &BTreeMap<String, String>) -> Result<(), String> {
        write_file(&self.path, keys)
    }
}

/// Wait for any other change to the key file at `path`, then hold it. The lock
/// is on a file of its own, and the system lets it go if the process stops.
pub fn lock_at(path: &Path) -> Result<Locked, String> {
    let fail = |e: std::io::Error| format!("Could not lock {}: {e}", path.display());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path.with_extension("json.lock")).map_err(fail)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Locked { path: path.to_path_buf(), _lock: file }),
            Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => std::thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::WouldBlock) => {
                return Err(format!("{} is busy with another key change. Try again.", path.display()));
            }
            Err(TryLockError::Error(e)) => return Err(fail(e)),
        }
    }
}

fn saved(name: &str) -> Option<String> {
    let key = match store()? {
        #[cfg(target_os = "macos")]
        Store::Keychain => keychain(name).ok()?.get_password().ok()?,
        Store::File(path) => read_at(&path).remove(name)?,
    };
    Some(key.trim().to_string()).filter(|k| !k.is_empty())
}

#[cfg(target_os = "macos")]
fn keychain(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, name).map_err(|e| format!("Could not open the Keychain: {e}"))
}

#[cfg(target_os = "macos")]
fn keychain_get(name: &str) -> Result<Option<String>, String> {
    match keychain(name)?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Could not read the key from the Keychain: {e}")),
    }
}

#[cfg(target_os = "macos")]
fn keychain_put(name: &str, key: Option<&str>) -> Result<(), String> {
    match key {
        Some(key) => keychain(name)?.set_password(key).map_err(|e| format!("Could not save the key in the Keychain: {e}")),
        None => match keychain(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Could not remove the key from the Keychain: {e}")),
        },
    }
}

/// Write the whole file through a private temp file of its own, so a crash never
/// leaves half a file and the keys are never readable by others.
fn write_file(path: &Path, keys: &BTreeMap<String, String>) -> Result<(), String> {
    use std::io::Write;
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let fail = |e: std::io::Error| format!("Could not save the key in {}: {e}", path.display());
    let text = serde_json::to_string_pretty(keys).map_err(|e| fail(e.into()))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temp = path.with_extension(format!("json.{}-{now}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp).map_err(fail)?;
    let written = (|| {
        #[cfg(unix)]
        std::fs::set_permissions(&temp, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        swap(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.map_err(fail)
}

/// Rename `temp` over `path`, waiting out a program that has it open for a moment.
fn swap(temp: &Path, path: &Path) -> std::io::Result<()> {
    let mut tries = 1;
    loop {
        match std::fs::rename(temp, path) {
            Err(e) if e.kind() == ErrorKind::PermissionDenied && tries < TRIES => std::thread::sleep(PAUSE),
            done => return done,
        }
        tries += 1;
    }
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

        std::fs::write(&file, r#"{"GOOD":"k","BAD":7}"#).unwrap();
        assert_eq!(try_read_at(&file).unwrap_err(), "the entry \"BAD\" is not text");
        assert_eq!(read_at(&file)["GOOD"], "k", "a lookup still finds the good ones");

        let mut map = BTreeMap::new();
        map.insert("OPENAI_API_KEY".into(), "sk-test".into());
        lock_at(&file).unwrap().write(&map).unwrap();
        assert_eq!(try_read_at(&file).unwrap(), map);

        let _ = std::fs::remove_dir_all(dir);
    }

    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-keys-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn put(path: &Path, name: &str, key: Option<&str>) -> Result<(), String> {
        change_file(path, &[(name, key)])
    }

    /// Not a test of its own: the other process in the tests below.
    #[test]
    fn other_process() {
        let Ok(path) = std::env::var("APEX_KEYS_TEST_FILE") else { return };
        let path = PathBuf::from(path);
        if std::env::var("APEX_KEYS_TEST_ROLE").as_deref() == Ok("hold") {
            let _held = lock_at(&path).unwrap();
            std::fs::write(path.with_extension("held"), "").unwrap();
            std::thread::sleep(Duration::from_secs(60));
        } else {
            for n in 0..20 {
                put(&path, &format!("CHILD_{n}"), Some("child")).unwrap();
            }
        }
    }

    fn other(path: &Path, role: &str) -> std::process::Child {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "keys::tests::other_process"])
            .env("APEX_KEYS_TEST_FILE", path)
            .env("APEX_KEYS_TEST_ROLE", role)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn changes_at_once_lose_nothing_even_across_processes() {
        let dir = folder("at-once");
        let path = dir.join(FILE);
        for n in 0..8 {
            put(&path, &format!("OLD_{n}"), Some("old")).unwrap();
        }
        let mut child = other(&path, "save");
        std::thread::scope(|scope| {
            for n in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    put(path, &format!("NEW_{n}"), Some("new")).unwrap();
                    put(path, &format!("OLD_{n}"), None).unwrap();
                });
            }
        });
        assert!(child.wait().unwrap().success());
        let keys = try_read_at(&path).unwrap();
        assert_eq!(keys.len(), 28, "{keys:?}");
        assert!((0..8).all(|n| keys.contains_key(&format!("NEW_{n}"))) && (0..20).all(|n| keys.contains_key(&format!("CHILD_{n}"))));
        assert_eq!(names_in(&dir), [FILE.to_string(), format!("{FILE}.lock")], "no temp file is left");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_or_unreadable_file_is_left_as_it_was() {
        let dir = folder("damaged");
        let path = dir.join(FILE);
        put(&path, "GONE", None).unwrap();
        assert!(names_in(&dir).is_empty(), "nothing to forget makes nothing");

        for damaged in ["{ bad json", "", "[]", r#"{"A":"k","B":null}"#] {
            std::fs::write(&path, damaged).unwrap();
            for key in [Some("new"), None] {
                let why = put(&path, "A", key).unwrap_err();
                assert!(why.contains(&path.display().to_string()), "{why}");
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
        }

        // A folder in the file's place can't be read on any system.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(put(&path, "A", Some("new")).unwrap_err().starts_with("Could not read"));
        assert!(path.is_dir());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_is_waited_for_then_reported() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = folder("held");
        let path = dir.join(FILE);
        put(&path, "A", Some("one")).unwrap();
        let hold = || OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();

        let held = hold();
        assert!(put(&path, "B", Some("two")).unwrap_err().starts_with("Could not read"));
        drop(held);

        let held = hold();
        let letting_go = std::thread::spawn(move || {
            std::thread::sleep(PAUSE);
            drop(held);
        });
        put(&path, "B", Some("two")).unwrap();
        letting_go.join().unwrap();
        assert_eq!(try_read_at(&path).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_swap_leaves_no_temp_file() {
        let dir = folder("swap");
        let path = dir.join(FILE);
        std::fs::create_dir(&path).unwrap();
        assert!(write_file(&path, &BTreeMap::new()).unwrap_err().starts_with("Could not save"));
        assert_eq!(names_in(&dir), [FILE]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_change_gives_up_on_a_busy_file_and_a_stopped_process_lets_go() {
        let dir = folder("busy");
        let path = dir.join(FILE);
        put(&path, "A", Some("one")).unwrap();
        let mut child = other(&path, "hold");
        let start = Instant::now();
        while !path.with_extension("held").exists() {
            assert!(start.elapsed() < Duration::from_secs(30), "the other process never took the lock");
            std::thread::sleep(PAUSE);
        }
        let start = Instant::now();
        assert!(put(&path, "B", Some("two")).unwrap_err().contains("busy"));
        assert!(start.elapsed() >= LOCK_WAIT);
        child.kill().unwrap();
        child.wait().unwrap();
        put(&path, "B", Some("two")).unwrap();
        assert_eq!(try_read_at(&path).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pair_that_half_fails_is_put_back() {
        for (first, second) in [(Some("new-id"), Some("new-secret")), (None, None)] {
            let held = std::cell::RefCell::new(BTreeMap::from([("ID".to_string(), "old-id".to_string()), ("SECRET".to_string(), "old-secret".to_string())]));
            let before = held.borrow().clone();
            let why = all_or_back(
                &[("ID", first), ("SECRET", second)],
                |name| Ok(held.borrow().get(name).cloned()),
                |name, key| {
                    if name == "SECRET" {
                        return Err("refused".into());
                    }
                    match key {
                        Some(key) => held.borrow_mut().insert(name.into(), key.into()),
                        None => held.borrow_mut().remove(name),
                    };
                    Ok(())
                },
            );
            assert_eq!(why, Err("refused".into()));
            assert_eq!(*held.borrow(), before);
        }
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
