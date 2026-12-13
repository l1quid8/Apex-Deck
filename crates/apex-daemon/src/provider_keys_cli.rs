// SPDX-License-Identifier: Apache-2.0
//! `apex-daemon keys provider …`: read and write the provider API keys
//! (`OPENAI_API_KEY`, `VENICE_SIDECAR_API_KEY`, …) that Deck's bots and its
//! HTTP gateway use.
//!
//! A key is never taken from the command line: `set` reads it from stdin, so it
//! stays out of shell history and `ps`. `list` shows where each key lives and
//! whether the two stores disagree, and never prints a key.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::paths;

/// The separate app whose store `--scope gateway` writes.
const GATEWAY_APP_ID: &str = "apex-model-gateway";
/// The file both stores use, inside their own data folders.
const FILE: &str = "api-keys.json";

/// Key names Deck asks for that are not model-gateway providers.
const EXTRA_NAMES: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "META_API_KEY",
    "VENICE_SIDECAR_API_KEY",
];

/// Which store a write touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Deck's own `api-keys.json`: what bots and the gateway read.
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

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl ProviderKeysAction {
    fn gateway_dir(&self) -> Option<PathBuf> {
        match self {
            Self::List { gateway_dir }
            | Self::Set { gateway_dir, .. }
            | Self::Remove { gateway_dir, .. } => gateway_dir.clone(),
        }
    }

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
usage: apex-daemon keys provider list [--gateway-dir PATH]
       apex-daemon keys provider set NAME [--scope deck|gateway|both] [--gateway-dir PATH]
       apex-daemon keys provider remove NAME [--scope deck|gateway|both] [--gateway-dir PATH]

Provider API keys such as OPENAI_API_KEY, DEEPSEEK_API_KEY, VENICE_API_KEY and
VENICE_SIDECAR_API_KEY: the ones Deck's bots and its OpenAI-compatible gateway
read. `set` takes the key from stdin, never from the command line, so it stays
out of shell history and `ps`:

  printf '%s' \"$KEY\" | apex-daemon keys provider set VENICE_SIDECAR_API_KEY

By default `set` and `remove` write both stores: Deck's api-keys.json, which is
the copy bots and the gateway actually read, and the separate apex-model-gateway
app's file. --scope deck or --scope gateway narrows the write to one store. A
bare --gateway (or -mgw) is shorthand for --scope gateway, so it narrows to the
gateway only. `list` reports both stores and flags keys whose two copies
disagree; it never prints a key. Names use letters, digits and underscores.";

/// Parse what follows `keys provider`.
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
    let mut gateway_dir = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} needs a value")))
        };
        match arg.as_str() {
            "--scope" | "--scopes" => scope = Scope::parse(&value("--scope")?).map_err(usage)?,
            // Shorthand that narrows the write to the gateway's store only.
            "--gateway" | "-mgw" => scope = Scope::Gateway,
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

fn read(path: &Path) -> BTreeMap<String, String> {
    apex_adapters::keys::read_at(path)
        .into_iter()
        .filter(|(_, key)| !key.trim().is_empty())
        .collect()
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

/// Do the work, given an already-read key (only `set` uses it).
fn execute(
    deck_path: &Path,
    gateway_path: &Path,
    action: ProviderKeysAction,
    key: Option<&str>,
) -> Result<Value, String> {
    match action {
        ProviderKeysAction::List { .. } => {
            let deck = read(deck_path);
            let gateway = read(gateway_path);
            let rows: Vec<Value> = names(&deck, &gateway)
                .into_iter()
                .map(|name| {
                    let (in_deck, in_gateway) = (deck.get(&name), gateway.get(&name));
                    let same = match (in_deck, in_gateway) {
                        (Some(a), Some(b)) => Some(a.trim() == b.trim()),
                        _ => None,
                    };
                    json!({
                        "name": name,
                        "deck": state(&deck, &name),
                        "gateway": state(&gateway, &name),
                        "environment": in_environment(&name),
                        "storesAgree": same,
                    })
                })
                .collect();
            Ok(json!({
                "deckKeys": deck_path.display().to_string(),
                "gatewayKeys": gateway_path.display().to_string(),
                "keys": rows,
            }))
        }
        ProviderKeysAction::Set { name, scope, .. } => {
            let key = key.unwrap_or("").trim();
            if !apex_adapters::keys::valid_name(&name) {
                return Err(format!(
                    "\"{name}\" can't be used as a key name. Use letters, digits and underscores."
                ));
            }
            if key.is_empty() {
                return Err("no key on stdin: pipe the key in, e.g. printf '%s' \"$KEY\" | apex-daemon keys provider set NAME".into());
            }
            let mut saved = Vec::new();
            if scope.writes_deck() {
                let mut keys = read(deck_path);
                keys.insert(name.clone(), key.to_string());
                apex_adapters::keys::write_at(deck_path, &keys)?;
                saved.push(deck_path.display().to_string());
            }
            if scope.writes_gateway() {
                let mut keys = read(gateway_path);
                keys.insert(name.clone(), key.to_string());
                apex_adapters::keys::write_at(gateway_path, &keys)?;
                saved.push(gateway_path.display().to_string());
            }
            Ok(json!({ "name": name, "saved": saved, "environment": in_environment(&name) }))
        }
        ProviderKeysAction::Remove { name, scope, .. } => {
            if !apex_adapters::keys::valid_name(&name) {
                return Ok(json!({ "name": name, "removed": [] }));
            }
            let mut removed = Vec::new();
            for (write, path) in [
                (scope.writes_deck(), deck_path),
                (scope.writes_gateway(), gateway_path),
            ] {
                if !write {
                    continue;
                }
                let mut keys = read(path);
                if keys.remove(&name).is_some() {
                    apex_adapters::keys::write_at(path, &keys)?;
                    removed.push(path.display().to_string());
                }
            }
            Ok(json!({
                "name": name,
                "removed": removed,
                "environment": in_environment(&name),
            }))
        }
    }
}

pub fn run(data_dir: Option<PathBuf>, action: ProviderKeysAction) -> Result<(), String> {
    let host = paths::host_paths(data_dir)?;
    let deck_path = host.data.join(FILE);
    let gateway_path = gateway_keys_path(action.gateway_dir())?;
    let key = match &action {
        ProviderKeysAction::Set { .. } => {
            let mut buffer = String::new();
            std::io::stdin()
                .read_to_string(&mut buffer)
                .map_err(|e| format!("could not read the key from stdin: {e}"))?;
            Some(buffer)
        }
        _ => None,
    };
    let answer = execute(&deck_path, &gateway_path, action.clone(), key.as_deref())?;
    // On a Mac Deck reads its keys from the Keychain, not this file, so the
    // same write is mirrored there.
    #[cfg(target_os = "macos")]
    if action.scope().is_some_and(Scope::writes_deck) {
        match (action.name(), key.as_deref()) {
            (Some(name), Some(key)) => apex_adapters::keys::save(name, key)?,
            (Some(name), None) => apex_adapters::keys::remove(name)?,
            (None, _) => {}
        }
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
        assert_eq!(read(&deck)["OPENAI_API_KEY"], "sk-deck");
        assert!(read(&gateway).is_empty());

        // The two copies now disagree, and `list` says so without the value.
        execute(&deck, &gateway, ProviderKeysAction::Set {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Gateway,
            gateway_dir: None,
        }, Some("sk-gateway")).unwrap();
        let listed = execute(&deck, &gateway, ProviderKeysAction::List { gateway_dir: None }, None).unwrap();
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
        assert_eq!(read(&deck)["OPENAI_API_KEY"], read(&gateway)["OPENAI_API_KEY"]);

        execute(&deck, &gateway, ProviderKeysAction::Remove {
            name: "OPENAI_API_KEY".into(),
            scope: Scope::Gateway,
            gateway_dir: None,
        }, None).unwrap();
        assert!(read(&gateway).is_empty());
        assert_eq!(read(&deck)["OPENAI_API_KEY"], "sk-deck");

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
    fn set_refuses_an_empty_key_or_a_bad_name() {
        let dir = temp_dir("refuse");
        let path = dir.join(FILE);
        let err = execute(
            &path,
            &path,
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
    fn a_key_only_in_the_environment_is_reported_as_such() {
        let dir = temp_dir("env");
        let path = dir.join(FILE);
        let name = "GROQ_API_KEY";
        std::env::set_var(name, "from-env");
        let listed = execute(&path, &path, ProviderKeysAction::List { gateway_dir: None }, None).unwrap();
        std::env::remove_var(name);
        let row = listed["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == json!(name))
            .cloned();
        assert!(!listed.to_string().contains("from-env"));
        let row = row.expect("a known name is always listed");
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
