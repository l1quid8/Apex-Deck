// SPDX-License-Identifier: Apache-2.0
//! `apex-daemon keys set|remove|provider …`: read and write the provider API keys
//! (`OPENAI_API_KEY`, `VENICE_SIDECAR_API_KEY`, …) that Deck's bots and its
//! HTTP gateway use.
//!
//! A key is never taken from the command line: `set` reads it from stdin, so it
//! stays out of shell history and `ps`. `list` shows where each key lives and
//! whether the two stores disagree, and never prints a key.
//!
//! On a Mac Deck keeps its keys in the login Keychain, so the deck store there
//! is the Keychain unless `--data-dir` names a folder explicitly; then the
//! file in that folder is used and the Keychain is left alone.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::paths;

/// The separate app whose store `--scope gateway` writes.
const GATEWAY_APP_ID: &str = "apex-model-gateway";
/// The file both stores use, inside their own data folders.
const FILE: &str = "api-keys.json";
/// Most a piped key may be, so a mistaken `cat bigfile` can't eat memory.
const MAX_KEY_BYTES: u64 = 64 * 1024;
/// How the answer names Deck's own store when that store is the Keychain.
#[cfg(target_os = "macos")]
const KEYCHAIN_LABEL: &str = "the login Keychain";

/// Key names Deck asks for that are not model-gateway providers.
const EXTRA_NAMES: &[&str] = &["ANTHROPIC_API_KEY", "META_API_KEY", "VENICE_SIDECAR_API_KEY"];

/// Which store a write touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Deck's own keys: the Keychain on a Mac, else `api-keys.json`.
    Deck,
    /// The separate `apex-model-gateway` app's copy.
    Gateway,
    /// Both stores. The default, so the two copies can't drift apart.
    Both,
}

impl Scope {
    fn parse(raw: &str) -> Result<Scope, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "deck" | "apex-deck" => Ok(Scope::Deck),
            "gateway" | "mgw" => Ok(Scope::Gateway),
            "both" | "all" => Ok(Scope::Both),
            other => Err(format!("unknown --scope '{other}': say deck, gateway or both")),
        }
    }

    fn writes_deck(self) -> bool {
        matches!(self, Scope::Deck | Scope::Both)
    }

    fn writes_gateway(self) -> bool {
        matches!(self, Scope::Gateway | Scope::Both)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderKeysAction {
    /// Every known key name and where it is saved; never a key.
    List { gateway_dir: Option<PathBuf> },
    Set {
        name: String,
        scope: Scope,
        gateway_dir: Option<PathBuf>,
    },
    Remove {
        name: String,
        scope: Scope,
        gateway_dir: Option<PathBuf>,
    },
}

impl ProviderKeysAction {
    fn gateway_dir(&self) -> Option<PathBuf> {
        match self {
            Self::List { gateway_dir }
            | Self::Set { gateway_dir, .. }
            | Self::Remove { gateway_dir, .. } => gateway_dir.clone(),
        }
    }

    /// The store a write touches; `list` touches neither.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn scope(&self) -> Option<Scope> {
        match self {
            Self::List { .. } => None,
            Self::Set { scope, .. } | Self::Remove { scope, .. } => Some(*scope),
        }
    }

    fn name(&self) -> Option<&str> {
        match self {
            Self::List { .. } => None,
            Self::Set { name, .. } | Self::Remove { name, .. } => Some(name),
        }
    }
}

pub const USAGE: &str = "\
usage: apex-daemon keys set NAME [--gateway] [--scope deck|gateway|both] [--gateway-dir PATH]
       apex-daemon keys remove NAME [--gateway] [--scope deck|gateway|both] [--gateway-dir PATH]
       apex-daemon keys provider list [--gateway-dir PATH]
       apex-daemon keys provider set NAME [--gateway] [--scope deck|gateway|both] [--gateway-dir PATH]
       apex-daemon keys provider remove NAME [--gateway] [--scope deck|gateway|both] [--gateway-dir PATH]

Provider API keys such as OPENAI_API_KEY, DEEPSEEK_API_KEY, VENICE_API_KEY and
VENICE_SIDECAR_API_KEY: the ones Deck's bots and its OpenAI-compatible gateway
read. `set` takes the key from stdin, never from the command line, so it stays
out of shell history and `ps`:

  printf '%s' \"$KEY\" | apex-daemon keys set VENICE_SIDECAR_API_KEY

By default `set` and `remove` write both stores: Deck's own keys, which is the
copy bots and the gateway actually read, and the separate apex-model-gateway
app's file. --scope deck or --scope gateway narrows the write to one store. A
bare --gateway (or -mgw) is shorthand for --scope gateway, so it narrows to the
gateway only. `list` reports both stores and flags keys whose two copies
disagree; it never prints a key. Names use letters, digits and underscores.

`apex-daemon keys list|issue|update|revoke` is a different thing: the model
gateway's own `apx_sk_...` client keys.";

/// Parse what follows `keys provider`, or what follows `keys` when the word is
/// `set` or `remove` (which the gateway's `apx_sk_` keys don't use).
pub fn parse(args: &[String]) -> Result<ProviderKeysAction, String> {
    let usage = |why: String| format!("{why}\n\n{USAGE}");
    let (verb, rest) = match args.split_first() {
        Some((verb, rest)) => (verb.as_str(), rest),
        None => return Err(usage("say list, set, or remove".into())),
    };
    if verb == "list" {
        let mut gateway_dir = None;
        let mut iter = rest.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--gateway-dir" => {
                    gateway_dir = Some(PathBuf::from(
                        iter.next().ok_or_else(|| usage("--gateway-dir needs a value".into()))?,
                    ))
                }
                "--scope" | "--scopes" => {
                    return Err(usage(
                        "list reports both stores; --scope only picks where set and remove write"
                            .into(),
                    ))
                }
                other => return Err(usage(format!("unknown argument {other}"))),
            }
        }
        return Ok(ProviderKeysAction::List { gateway_dir });
    }
    if verb != "set" && verb != "remove" {
        return Err(usage(format!("unknown word {verb}: say list, set, or remove")));
    }
    let mut name: Option<String> = None;
    // Writing both stores by default keeps Deck and the gateway from drifting.
    let mut scope = Scope::Both;
    let mut scope_flag: Option<&'static str> = None;
    let mut gateway_dir = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} needs a value")))
        };
        match arg.as_str() {
            "--scope" | "--scopes" => {
                if scope_flag.is_some_and(|seen| seen != "--scope") {
                    return Err(usage(
                        "--scope and --gateway ask for different stores; say one of them".into(),
                    ));
                }
                scope = Scope::parse(&value("--scope")?).map_err(usage)?;
                scope_flag = Some("--scope");
            }
            // Shorthand that narrows the write to the gateway's store only.
            "--gateway" | "-mgw" => {
                if scope_flag == Some("--scope") {
                    return Err(usage(
                        "--scope and --gateway ask for different stores; say one of them".into(),
                    ));
                }
                scope = Scope::Gateway;
                scope_flag = Some("--gateway");
            }
            "--gateway-dir" => gateway_dir = Some(PathBuf::from(value("--gateway-dir")?)),
            other if other.starts_with('-') => {
                return Err(usage(format!("unknown argument {other}")))
            }
            other => {
                if name.is_some() {
                    return Err(usage(format!("unexpected extra word {other}")));
                }
                name = Some(other.to_string());
            }
        }
    }
    let name = name.ok_or_else(|| usage(format!("{verb} needs a key name")))?;
    Ok(if verb == "set" {
        ProviderKeysAction::Set { name, scope, gateway_dir }
    } else {
        ProviderKeysAction::Remove { name, scope, gateway_dir }
    })
}

/// The other app's `api-keys.json`: `--gateway-dir` when given, otherwise the
/// same data home Deck uses, under the gateway app's folder.
pub fn gateway_keys_path(flag: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(dir) = flag {
        return Ok(std::path::absolute(&dir)
            .map_err(|e| format!("could not resolve --gateway-dir {}: {e}", dir.display()))?
            .join(FILE));
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(PathBuf::from)
        .ok_or("there is no home folder; pass --gateway-dir")?;
    let os = paths::Os::current();
    let platform_data_home = std::env::var_os(if os == paths::Os::Windows {
        "APPDATA"
    } else {
        "XDG_DATA_HOME"
    });
    // The same base Deck uses, minus Deck's own folder name.
    let deck = paths::default_data_dir(os, &home, platform_data_home.as_deref());
    let base = deck
        .parent()
        .ok_or_else(|| format!("could not find the data folder above {}", deck.display()))?;
    Ok(base.join(GATEWAY_APP_ID).join(FILE))
}

/// Where Deck's own keys live for this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeckStore {
    /// A Mac's login Keychain, which is what the app reads.
    #[cfg(target_os = "macos")]
    Keychain,
    /// `api-keys.json` inside a folder.
    File,
}

/// The Keychain holds Deck's keys on a Mac, but only when the folder is the
/// one the app itself uses; an explicit `--data-dir` stays in that folder.
fn deck_store(data_dir: Option<&Path>) -> DeckStore {
    #[cfg(target_os = "macos")]
    if data_dir.is_none() {
        return DeckStore::Keychain;
    }
    let _ = data_dir;
    DeckStore::File
}

/// Every key in the file at `path`, failing instead of guessing: a store that
/// exists but can't be read or parsed must never be overwritten with less.
fn read(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let keys = apex_adapters::keys::try_read_at(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    Ok(keys
        .into_iter()
        .filter(|(_, key)| !key.trim().is_empty())
        .collect())
}

/// Known names first, then anything else either store holds.
fn names(deck: &BTreeMap<String, String>, gateway: &BTreeMap<String, String>) -> Vec<String> {
    // The gateway's own providers first, in their declared order, then the
    // other names Deck asks for, then whatever else either store holds.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut all: Vec<String> = crate::gateway_http::KNOWN_API_PROVIDERS
        .iter()
        .map(|provider| provider.key_env.to_string())
        .chain(EXTRA_NAMES.iter().map(|name| name.to_string()))
        .filter(|name| seen.insert(name.clone()))
        .collect();
    let mut rest: Vec<String> = deck
        .keys()
        .chain(gateway.keys())
        .filter(|name| seen.insert((*name).clone()))
        .cloned()
        .collect();
    rest.sort();
    all.extend(rest);
    all
}

fn state(map: &BTreeMap<String, String>, name: &str) -> &'static str {
    if map.contains_key(name) { "saved" } else { "missing" }
}

fn in_environment(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
}

/// Whether two paths name one file, however its folder is spelled.
fn same_file(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| Some((std::fs::canonicalize(path.parent()?).ok()?, path.file_name()?.to_owned()));
    one == other || real(one).is_some_and(|one| Some(one) == real(other))
}

/// Make one change to every file in `paths`, all of them locked and read before
/// any is written. `change` says whether a file needs writing. Returns the
/// files written.
fn rewrite(paths: &[PathBuf], change: impl Fn(&mut BTreeMap<String, String>) -> bool) -> Result<Vec<String>, String> {
    // Locked in one order everywhere, so two runs can't each hold what the other wants.
    let mut order: Vec<usize> = (0..paths.len()).collect();
    order.sort_by_key(|&at| &paths[at]);
    let mut locks: Vec<Option<apex_adapters::keys::Locked>> = paths.iter().map(|_| None).collect();
    for at in order {
        locks[at] = Some(apex_adapters::keys::lock_at(&paths[at])?);
    }
    let mut maps = paths.iter().map(|path| read(path)).collect::<Result<Vec<_>, _>>()?;
    let mut written: Vec<String> = Vec::new();
    for ((path, lock), keys) in paths.iter().zip(locks.iter().flatten()).zip(&mut maps) {
        if !change(keys) {
            continue;
        }
        lock.write(keys).map_err(|e| match written.is_empty() {
            true => e,
            false => format!("{e}. Already changed: {}. The two copies may now differ.", written.join(", ")),
        })?;
        written.push(path.display().to_string());
    }
    Ok(written)
}

/// The stores a write touches, in the order the answer lists them, with
/// duplicates dropped so one file is never written twice. Deck's own store is
/// the Keychain on a Mac, so it isn't a file there and isn't listed here.
fn targets(scope: Scope, store: DeckStore, deck_path: &Path, gateway_path: &Path) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = Vec::new();
    if scope.writes_deck() && store == DeckStore::File {
        targets.push(deck_path.to_path_buf());
    }
    if scope.writes_gateway() && !targets.iter().any(|path| same_file(path, gateway_path)) {
        targets.push(gateway_path.to_path_buf());
    }
    targets
}

/// The answer `list` prints: every name and where it lives, never a key.
fn list_answer(
    deck: &BTreeMap<String, String>,
    gateway: &BTreeMap<String, String>,
    deck_label: String,
    gateway_path: &Path,
) -> Value {
    let rows: Vec<Value> = names(deck, gateway)
        .into_iter()
        .map(|name| {
            let (in_deck, in_gateway) = (deck.get(&name), gateway.get(&name));
            let same = match (in_deck, in_gateway) {
                (Some(a), Some(b)) => Some(a.trim() == b.trim()),
                _ => None,
            };
            json!({
                "name": name,
                "deck": state(deck, &name),
                "gateway": state(gateway, &name),
                "environment": in_environment(&name),
                "storesAgree": same,
            })
        })
        .collect();
    json!({
        "deckKeys": deck_label,
        "gatewayKeys": gateway_path.display().to_string(),
        "keys": rows,
    })
}

/// Deck's keys as the app would see them: the Keychain on a Mac, so a key
/// saved in the Deck window is reported as saved here too. The Keychain
/// can't be listed, so each known name is asked for in turn.
#[cfg(target_os = "macos")]
fn keychain_map(gateway: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let empty = BTreeMap::new();
    names(&empty, gateway)
        .into_iter()
        .filter_map(|name| Some((name.clone(), apex_adapters::keys::saved_value(&name)?)))
        .collect()
}

/// Deck's keys as `list` should report them, and where they came from. On a
/// Mac that is the Keychain, which can't be listed, so each known name is
/// asked for in turn; elsewhere it is the file at `deck_path`.
fn read_deck(
    deck_path: &Path,
    store: DeckStore,
    gateway: &BTreeMap<String, String>,
) -> Result<(BTreeMap<String, String>, String), String> {
    #[cfg(target_os = "macos")]
    if store == DeckStore::Keychain {
        return Ok((keychain_map(gateway), KEYCHAIN_LABEL.to_string()));
    }
    let _ = (store, gateway);
    Ok((read(deck_path)?, deck_path.display().to_string()))
}

/// Do the work, given an already-read key (only `set` uses it). Deck's own
/// store is `store`: the Keychain on a Mac, else the file at `deck_path`.
fn execute(
    deck_path: &Path,
    gateway_path: &Path,
    store: DeckStore,
    action: ProviderKeysAction,
    key: Option<&str>,
) -> Result<Value, String> {
    match action {
        ProviderKeysAction::List { .. } => {
            let gateway = read(gateway_path)?;
            let (deck, deck_label) = read_deck(deck_path, store, &gateway)?;
            Ok(list_answer(&deck, &gateway, deck_label, gateway_path))
        }
        ProviderKeysAction::Set { name, scope, .. } => {
            let key = key.unwrap_or("").trim();
            if !apex_adapters::keys::valid_name(&name) {
                return Err(format!(
                    "\"{name}\" can't be used as a key name. Use letters, digits and underscores."
                ));
            }
            if key.is_empty() {
                return Err("no key on stdin: pipe the key in, e.g. printf '%s' \"$KEY\" | apex-daemon keys set NAME".into());
            }
            let saved = rewrite(&targets(scope, store, deck_path, gateway_path), |keys| {
                keys.insert(name.clone(), key.to_string());
                true
            })?;
            Ok(json!({
                "name": name,
                "saved": saved_answer(saved, store, scope),
                "environment": in_environment(&name),
            }))
        }
        ProviderKeysAction::Remove { name, scope, .. } => {
            if !apex_adapters::keys::valid_name(&name) {
                return Ok(json!({ "name": name, "removed": [] }));
            }
            // Deck's own store is the Keychain on a Mac, and the Keychain can
            // only report a key that is really there, so ask it before the
            // answer claims a removal that never happened.
            #[cfg(target_os = "macos")]
            let in_keychain = store == DeckStore::Keychain
                && scope.writes_deck()
                && keychain_holds(&name);
            // A store with no file has nothing to forget, and gets no folder made for it.
            let mut paths = targets(scope, store, deck_path, gateway_path);
            paths.retain(|path| !matches!(path.try_exists(), Ok(false)));
            #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
            let mut removed = rewrite(&paths, |keys| keys.remove(&name).is_some())?;
            #[cfg(target_os = "macos")]
            if in_keychain {
                removed.insert(0, KEYCHAIN_LABEL.to_string());
            }
            Ok(json!({
                "name": name,
                "removed": removed,
                "environment": in_environment(&name),
            }))
        }
    }
}

/// Where a write landed, as `list` names the stores. On a Mac Deck's own store
/// is the Keychain, which `run` writes right after this, so the answer names it
/// instead of a file that was never touched.
fn saved_answer(paths: Vec<String>, store: DeckStore, scope: Scope) -> Vec<String> {
    let _ = (store, scope);
    #[cfg(not(target_os = "macos"))]
    {
        // Deck's own store is a file everywhere else, so every write is a path.
        paths
    }
    #[cfg(target_os = "macos")]
    {
        let mut saved = paths;
        if store == DeckStore::Keychain && scope.writes_deck() {
            saved.insert(0, KEYCHAIN_LABEL.to_string());
        }
        saved
    }
}

/// Whether the Keychain really holds `name`. The Keychain can't be listed, so
/// a removal is only reported after asking for the key.
#[cfg(target_os = "macos")]
fn keychain_holds(name: &str) -> bool {
    apex_adapters::keys::saved_value(name).is_some()
}

/// Read the key from stdin. A terminal would echo it and never end, so that is
/// refused with the pipe to use instead.
fn read_key() -> Result<String, String> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err("no key on stdin: pipe the key in, e.g. printf '%s' \"$KEY\" | apex-daemon keys set NAME".into());
    }
    let mut bytes = Vec::new();
    // One byte past the cap, so too much input is refused instead of quietly
    // saving a key cut in half (or failing UTF-8 on a split codepoint).
    stdin
        .lock()
        .take(MAX_KEY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("could not read the key from stdin: {e}"))?;
    if bytes.len() as u64 > MAX_KEY_BYTES {
        return Err(format!(
            "the key on stdin is longer than {} bytes; check what is being piped in",
            MAX_KEY_BYTES
        ));
    }
    String::from_utf8(bytes)
        .map_err(|e| format!("could not read the key from stdin: {e}"))
}

pub fn run(data_dir: Option<PathBuf>, action: ProviderKeysAction) -> Result<(), String> {
    let host = paths::host_paths(data_dir.clone())?;
    let deck_path = host.data.join(FILE);
    let gateway_path = gateway_keys_path(action.gateway_dir())?;
    // Check the name before touching stdin, so a typo fails instead of hanging.
    if let Some(name) = action.name() {
        if !apex_adapters::keys::valid_name(name) {
            return Err(format!(
                "\"{name}\" can't be used as a key name. Use letters, digits and underscores."
            ));
        }
    }
    let store = deck_store(data_dir.as_deref());
    let key = match &action {
        ProviderKeysAction::Set { .. } => Some(read_key()?),
        _ => None,
    };
    // Point the key store at Deck's own folder first: on a Mac that is the
    // Keychain the app reads, and `list` needs it to ask the Keychain.
    #[cfg(target_os = "macos")]
    if store == DeckStore::Keychain {
        apex_adapters::keys::use_folder(&host.data);
    }
    // The files are written first, so a store that can't be read stops the run
    // before the Keychain is touched rather than after.
    let answer = execute(&deck_path, &gateway_path, store, action.clone(), key.as_deref())?;
    // On a Mac Deck's own store is the Keychain, so no plaintext copy is left
    // behind in `api-keys.json` and the answer names the Keychain instead.
    #[cfg(target_os = "macos")]
    if store == DeckStore::Keychain && action.scope().is_some_and(Scope::writes_deck) {
        let done = match (action.name(), key.as_deref()) {
            (Some(name), Some(key)) => apex_adapters::keys::save(name, key),
            (Some(name), None) => apex_adapters::keys::remove(name),
            (None, _) => Ok(()),
        };
        done.map_err(|e| match action.scope().is_some_and(Scope::writes_gateway) {
            true => format!("{e}. The gateway file {} was handled first, so the two copies may differ.", gateway_path.display()),
            false => e,
        })?;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&answer).map_err(|e| e.to_string())?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_slice(args: &[&str]) -> Result<ProviderKeysAction, String> {
        super::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_list_set_and_remove() {
        assert_eq!(
            parse_slice(&["list"]),
            Ok(ProviderKeysAction::List { gateway_dir: None })
        );
        assert_eq!(
            parse_slice(&["set", "VENICE_SIDECAR_API_KEY"]),
            Ok(ProviderKeysAction::Set {
                name: "VENICE_SIDECAR_API_KEY".into(),
                scope: Scope::Both,
                gateway_dir: None,
            })
        );
        assert_eq!(
            parse_slice(&["set", "--scope", "both", "OPENAI_API_KEY"]),
            Ok(ProviderKeysAction::Set {
                name: "OPENAI_API_KEY".into(),
                scope: Scope::Both,
                gateway_dir: None,
            })
        );
        assert_eq!(
            parse_slice(&["remove", "OPENAI_API_KEY", "--scope", "mgw"]),
            Ok(ProviderKeysAction::Remove {
                name: "OPENAI_API_KEY".into(),
                scope: Scope::Gateway,
                gateway_dir: None,
            })
        );
        assert!(parse_slice(&["set"]).unwrap_err().contains("needs a key name"));
        assert!(parse_slice(&["set", "A", "B"]).unwrap_err().contains("extra word"));
        assert!(parse_slice(&["set", "A", "--scope", "nowhere"]).unwrap_err().contains("deck, gateway or both"));
        // `--gateway` (or `-mgw`) narrows the default both-stores write.
        for flag in ["--gateway", "-mgw"] {
            assert_eq!(
                parse_slice(&["set", "OPENAI_API_KEY", flag]),
                Ok(ProviderKeysAction::Set {
                    name: "OPENAI_API_KEY".into(),
                    scope: Scope::Gateway,
                    gateway_dir: None,
                })
            );
        }
        assert_eq!(
            parse_slice(&["remove", "OPENAI_API_KEY", "-mgw"]),
            Ok(ProviderKeysAction::Remove {
                name: "OPENAI_API_KEY".into(),
                scope: Scope::Gateway,
                gateway_dir: None,
            })
        );
        assert_eq!(
            parse_slice(&["set", "OPENAI_API_KEY", "--scope", "deck"]),
            Ok(ProviderKeysAction::Set {
                name: "OPENAI_API_KEY".into(),
                scope: Scope::Deck,
                gateway_dir: None,
            })
        );
        // Two flags asking for different stores is a mistake, not a race.
        assert!(parse_slice(&["set", "A", "--scope", "deck", "--gateway"])
            .unwrap_err()
            .contains("different stores"));
        assert!(parse_slice(&["set", "A", "--gateway", "--scope", "both"])
            .unwrap_err()
            .contains("different stores"));
        assert!(parse_slice(&["list", "--scope", "both"]).unwrap_err().contains("both stores"));
        assert!(parse_slice(&["frobnicate"]).unwrap_err().contains("unknown word"));
        assert!(parse_slice(&[]).unwrap_err().contains("say list"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-provider-keys-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn set_and_remove_touch_only_the_chosen_store() {
        let deck_dir = temp_dir("deck");
        let gateway_dir = temp_dir("gateway");
        let deck = deck_dir.join(FILE);
        let gateway = gateway_dir.join(FILE);

        let set = |scope| {
            execute(
                &deck,
                &gateway,
                DeckStore::File,
                ProviderKeysAction::Set {
                    name: "OPENAI_API_KEY".into(),
                    scope,
                    gateway_dir: None,
                },
                Some("  sk-deck  \n"),
            )
            .unwrap()
        };

        let answer = set(Scope::Deck);
        assert_eq!(answer["saved"], json!([deck.display().to_string()]));
        assert_eq!(read(&deck).unwrap()["OPENAI_API_KEY"], "sk-deck");
        assert!(read(&gateway).unwrap().is_empty());

        // The two copies now disagree, and `list` says so without the value.
        execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::Set {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Gateway,
            gateway_dir: None,
        }, Some("sk-gateway")).unwrap();
        let listed = execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::List { gateway_dir: None }, None).unwrap();
        let row = listed["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == json!("OPENAI_API_KEY"))
            .unwrap()
            .clone();
        assert_eq!(row["deck"], json!("saved"));
        assert_eq!(row["gateway"], json!("saved"));
        assert_eq!(row["storesAgree"], json!(false));
        assert!(!listed.to_string().contains("sk-deck"));
        assert!(!listed.to_string().contains("sk-gateway"));

        let both = set(Scope::Both);
        assert_eq!(both["saved"].as_array().unwrap().len(), 2);
        assert_eq!(read(&deck).unwrap()["OPENAI_API_KEY"], read(&gateway).unwrap()["OPENAI_API_KEY"]);

        execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::Remove {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Gateway,
            gateway_dir: None,
        }, None).unwrap();
        assert!(read(&gateway).unwrap().is_empty());
        assert_eq!(read(&deck).unwrap()["OPENAI_API_KEY"], "sk-deck");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&deck).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(deck_dir);
        let _ = std::fs::remove_dir_all(gateway_dir);
    }

    #[test]
    fn one_file_is_written_once_even_when_both_stores_are_the_same() {
        let dir = temp_dir("same");
        let path = dir.join(FILE);
        assert_eq!(targets(Scope::Both, DeckStore::File, &path, &path), vec![path.clone()]);
        assert_eq!(targets(Scope::Deck, DeckStore::File, &path, &path), vec![path.clone()]);
        assert_eq!(targets(Scope::Gateway, DeckStore::File, &path, &path), vec![path.clone()]);
        // A Mac's Deck store is the Keychain, so Deck's file is not a target,
        // while the gateway's file still is.
        #[cfg(target_os = "macos")]
        {
            assert_eq!(targets(Scope::Deck, DeckStore::Keychain, &path, &path), Vec::<PathBuf>::new());
            assert_eq!(
                targets(Scope::Both, DeckStore::Keychain, &path, &path),
                vec![path.clone()]
            );
            assert_eq!(
                targets(Scope::Gateway, DeckStore::Keychain, &path, &path),
                vec![path.clone()]
            );
        }
        let answer = execute(&path, &path, DeckStore::File, ProviderKeysAction::Set {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Both,
            gateway_dir: None,
        }, Some("sk-one")).unwrap();
        assert_eq!(answer["saved"], json!([path.display().to_string()]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn set_refuses_an_empty_key_or_a_bad_name() {
        let dir = temp_dir("refuse");
        let path = dir.join(FILE);
        let err = execute(
            &path,
            &path,
            DeckStore::File,
            ProviderKeysAction::Set {
                name: "OPENAI_API_KEY".into(),
                scope: Scope::Deck,
                gateway_dir: None,
            },
            Some("   "),
        )
        .unwrap_err();
        assert!(err.contains("no key on stdin"), "{err}");
        let err = execute(
            &path,
            &path,
            DeckStore::File,
            ProviderKeysAction::Set {
                name: "BAD NAME".into(),
                scope: Scope::Deck,
                gateway_dir: None,
            },
            Some("k"),
        )
        .unwrap_err();
        assert!(err.contains("can't be used as a key name"), "{err}");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_store_is_never_overwritten() {
        let dir = temp_dir("corrupt");
        let deck = dir.join(FILE);
        let gateway = dir.join("gateway").join(FILE);
        std::fs::write(&deck, "{ this is not json").unwrap();
        let before = std::fs::read_to_string(&deck).unwrap();

        let err = execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::Set {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Both,
            gateway_dir: None,
        }, Some("sk-new")).unwrap_err();
        assert!(err.contains("could not read"), "{err}");
        assert_eq!(std::fs::read_to_string(&deck).unwrap(), before);
        assert!(!gateway.exists(), "the other store must not be written either");

        let err = execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::List { gateway_dir: None }, None).unwrap_err();
        assert!(err.contains("could not read"), "{err}");

        let err = execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::Remove {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Deck,
            gateway_dir: None,
        }, None).unwrap_err();
        assert!(err.contains("could not read"), "{err}");
        assert_eq!(std::fs::read_to_string(&deck).unwrap(), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn set_action(name: &str, scope: Scope) -> ProviderKeysAction {
        ProviderKeysAction::Set { name: name.into(), scope, gateway_dir: None }
    }

    #[test]
    fn a_damaged_second_store_leaves_the_first_alone() {
        let dir = temp_dir("second");
        let deck = dir.join(FILE);
        let gateway = dir.join("gateway").join(FILE);
        execute(&deck, &gateway, DeckStore::File, set_action("OLD_API_KEY", Scope::Both), Some("old")).unwrap();
        let before = std::fs::read_to_string(&deck).unwrap();
        std::fs::write(&gateway, "{ damaged").unwrap();
        for (action, key) in [
            (set_action("NEW_API_KEY", Scope::Both), Some("new")),
            (ProviderKeysAction::Remove { name: "OLD_API_KEY".into(), scope: Scope::Both, gateway_dir: None }, None),
        ] {
            let err = execute(&deck, &gateway, DeckStore::File, action, key).unwrap_err();
            assert!(err.contains("could not read"), "{err}");
            assert_eq!(std::fs::read_to_string(&deck).unwrap(), before);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_tool_and_the_app_changing_keys_at_once_lose_nothing() {
        let dir = temp_dir("at-once");
        let deck = dir.join(FILE);
        let gateway = dir.join("gateway").join(FILE);
        std::thread::scope(|scope| {
            for n in 0..6 {
                let (deck, gateway) = (&deck, &gateway);
                scope.spawn(move || execute(deck, gateway, DeckStore::File, set_action(&format!("TOOL_{n}"), Scope::Both), Some("tool")).unwrap());
                // What the app does: the same lock around its own read and write.
                scope.spawn(move || {
                    let lock = apex_adapters::keys::lock_at(deck).unwrap();
                    let mut keys = read(deck).unwrap();
                    keys.insert(format!("APP_{n}"), "app".into());
                    lock.write(&keys).unwrap();
                });
            }
        });
        assert_eq!(read(&deck).unwrap().len(), 12);
        assert_eq!(read(&gateway).unwrap().len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_key_in_the_environment_is_reported_as_such() {
        let dir = temp_dir("env");
        let deck = dir.join(FILE);
        let gateway = dir.join("gateway").join(FILE);
        // A name nothing else reads, so this can't race another test's env var.
        let name = "APEX_PROVIDER_KEYS_CLI_ENV_TEST";
        // The row has to exist before the environment can be reported on it, so
        // the gateway store holds the name and Deck's own store stays empty.
        execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::Set {
            name: name.into(),
            scope: Scope::Gateway,
            gateway_dir: None,
        }, Some("saved-in-gateway")).unwrap();
        std::env::set_var(name, "from-env");
        let listed = execute(&deck, &gateway, DeckStore::File, ProviderKeysAction::List { gateway_dir: None }, None).unwrap();
        std::env::remove_var(name);
        let row = listed["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == json!(name))
            .cloned();
        assert!(!listed.to_string().contains("from-env"));
        let row = row.expect("a name a store holds is always listed");
        assert_eq!(row["deck"], json!("missing"));
        assert_eq!(row["environment"], json!(true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn list_keeps_known_names_and_adds_the_ones_either_store_holds() {
        let deck = BTreeMap::from([("MY_CUSTOM_KEY".to_string(), "k".to_string())]);
        let gateway = BTreeMap::from([("GROQ_API_KEY".to_string(), "k".to_string())]);
        let names = names(&deck, &gateway);
        assert_eq!(names.first().map(String::as_str), Some("OPENAI_API_KEY"));
        assert!(names.contains(&"VENICE_SIDECAR_API_KEY".to_string()));
        assert!(names.contains(&"MY_CUSTOM_KEY".to_string()));
        assert!(names.contains(&"GROQ_API_KEY".to_string()));
        let unique: BTreeSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
    }
}
