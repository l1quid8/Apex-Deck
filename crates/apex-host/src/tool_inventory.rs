//! Persisted tool-server inventory keyed by `(provider, folder)` plus
//! per-room live overrides from completed turns and explicit Refresh requests.
//!
//! Automatic reads never launch MCP servers or open OAuth flows: they return
//! the live room entry if present, else the persisted `(provider, folder)`
//! cache, else a single deduplicated passive discovery (`codex mcp list --json`
//! or passive Claude config + plugin list).

use apex_core::server_request::{unified_computer_use_server, ToolServer};
use apex_core::AgentTool;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const FILENAME: &str = "tool-inventory.json";
const SCHEMA_VERSION: u32 = 1;

fn default_version() -> u32 {
    SCHEMA_VERSION
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolInventorySource {
    /// Confirmed by a live turn or an explicit Refresh tools check.
    Live,
    /// A live result remembered from another room or an earlier host session.
    Cached,
    /// Discovered passively without connecting to MCP servers.
    Passive,
    /// Not applicable or no inventory recorded yet.
    None,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolInventorySnapshot {
    pub servers: Vec<ToolServer>,
    pub checked_at_ms: Option<u64>,
    pub source: ToolInventorySource,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CachedEntry {
    pub servers: Vec<ToolServer>,
    pub checked_at_ms: u64,
    pub source: ToolInventorySource,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct PersistedInventory {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, CachedEntry>,
}

/// Stable cache key for a provider and working folder.
pub(crate) fn provider_folder_key(tool: AgentTool, cwd: Option<&Path>) -> Option<String> {
    let provider = match tool {
        AgentTool::ClaudeCode => "claude",
        AgentTool::Codex => "codex",
        _ => return None,
    };
    let folder = match cwd {
        Some(path) => {
            let raw = path.to_string_lossy();
            let trimmed = raw.trim_end_matches(['/', '\\']);
            if trimmed.is_empty() && !raw.is_empty() {
                "/".to_string()
            } else {
                trimmed.to_string()
            }
        }
        None => String::new(),
    };
    Some(format!("{provider}:{folder}"))
}

fn strip_computer_server(servers: Vec<ToolServer>) -> Vec<ToolServer> {
    let computer = unified_computer_use_server();
    servers.into_iter().filter(|s| !computer.matches(&s.token)).collect()
}

pub(crate) struct ToolInventoryStore {
    path: PathBuf,
    room_live: Mutex<HashMap<String, CachedEntry>>,
    disk: Mutex<BTreeMap<String, CachedEntry>>,
    /// Per `(provider, folder)` async lock so concurrent cold reads run one
    /// passive discovery instead of duplicating work.
    probe_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl ToolInventoryStore {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILENAME);
        let entries = crate::plain_file::read::<PersistedInventory>(&path)
            .ok()
            .flatten()
            .map(|record| record.entries)
            .unwrap_or_default();
        Self {
            path,
            room_live: Mutex::default(),
            disk: Mutex::new(entries),
            probe_locks: Mutex::default(),
        }
    }

    pub(crate) fn probe_lock(&self, provider_key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.probe_locks.lock().unwrap();
        Arc::clone(
            locks
                .entry(provider_key.to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    /// Look up the best known inventory for `(room, agent)` and `(provider, folder)`.
    pub(crate) fn lookup(&self, room: &str, agent: &str, provider_key: Option<&str>) -> Option<CachedEntry> {
        let room_key = format!("{room}:{agent}");
        if let Some(entry) = self.room_live.lock().unwrap().get(&room_key).cloned() {
            return Some(entry);
        }
        let key = provider_key?;
        self.disk.lock().unwrap().get(key).cloned().map(|mut entry| {
            if entry.source == ToolInventorySource::Live {
                entry.source = ToolInventorySource::Cached;
            }
            entry
        })
    }

    /// Confirmed live inventory in this room only — used for `!server` send
    /// validation so passive/cached entries never falsely block a real server.
    pub(crate) fn lookup_live_for_room(&self, room: &str, agent: &str) -> Option<Vec<ToolServer>> {
        self.room_live
            .lock()
            .unwrap()
            .get(&format!("{room}:{agent}"))
            .map(|entry| entry.servers.clone())
    }

    /// Record a live inventory from a completed turn or an explicit Refresh.
    pub(crate) fn record_live(
        &self,
        room: &str,
        agent: &str,
        provider_key: Option<&str>,
        servers: Vec<ToolServer>,
    ) -> CachedEntry {
        let entry = CachedEntry {
            servers: strip_computer_server(servers),
            checked_at_ms: now_ms(),
            source: ToolInventorySource::Live,
        };
        self.room_live
            .lock()
            .unwrap()
            .insert(format!("{room}:{agent}"), entry.clone());
        if let Some(key) = provider_key {
            let mut disk = self.disk.lock().unwrap();
            disk.insert(key.to_owned(), entry.clone());
            self.persist_locked(&disk);
        }
        entry
    }

    /// Record a passive discovery result for `(provider, folder)`. Never
    /// overwrites an existing `Live` entry for the same key.
    pub(crate) fn record_passive(&self, provider_key: &str, servers: Vec<ToolServer>) -> CachedEntry {
        let mut disk = self.disk.lock().unwrap();
        if let Some(existing) = disk.get(provider_key) {
            if existing.source == ToolInventorySource::Live {
                return CachedEntry { source: ToolInventorySource::Cached, ..existing.clone() };
            }
        }
        let entry = CachedEntry {
            servers: strip_computer_server(servers),
            checked_at_ms: now_ms(),
            source: ToolInventorySource::Passive,
        };
        disk.insert(provider_key.to_owned(), entry.clone());
        self.persist_locked(&disk);
        entry
    }

    pub(crate) fn clear_room_agent(&self, room: &str, agent: &str) {
        self.room_live.lock().unwrap().remove(&format!("{room}:{agent}"));
    }

    pub(crate) fn clear_room(&self, room: &str) {
        let prefix = format!("{room}:");
        self.room_live.lock().unwrap().retain(|key, _| !key.starts_with(&prefix));
    }

    fn persist_locked(&self, entries: &BTreeMap<String, CachedEntry>) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let record = PersistedInventory {
            version: SCHEMA_VERSION,
            entries: entries.clone(),
        };
        let _ = crate::plain_file::save(&self.path, &record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-tool-inv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn provider_folder_key_normalizes_trailing_slash() {
        assert_eq!(
            provider_folder_key(AgentTool::ClaudeCode, Some(Path::new("/work/app/"))),
            Some("claude:/work/app".into())
        );
        assert_eq!(
            provider_folder_key(AgentTool::Codex, Some(Path::new("/"))),
            Some("codex:/".into())
        );
        assert_eq!(
            provider_folder_key(AgentTool::Codex, None),
            Some("codex:".into())
        );
    }

    #[test]
    fn persisted_cache_survives_reload_and_live_beats_passive() {
        let dir = temp_dir("persist");
        let key = "claude:/work/app";
        {
            let store = ToolInventoryStore::load(&dir);
            let passive = store.record_passive(key, vec!["from-config".to_owned().into()]);
            assert_eq!(passive.source, ToolInventorySource::Passive);
            assert!(store.lookup_live_for_room("room-a", "claude").is_none());

            let live = store.record_live("room-a", "claude", Some(key), vec!["connected-mcp".to_owned().into()]);
            assert_eq!(live.source, ToolInventorySource::Live);
            assert_eq!(store.lookup_live_for_room("room-a", "claude").unwrap().len(), 1);

            // Passive discovery must not downgrade a Live entry.
            let kept = store.record_passive(key, vec!["stale-config".to_owned().into()]);
            assert_eq!(kept.source, ToolInventorySource::Cached);
            assert_eq!(kept.servers[0].token, "connected-mcp");

            // Clearing a room removes only its room_live entry, not disk cache.
            store.clear_room("room-a");
            assert!(store.lookup_live_for_room("room-a", "claude").is_none());
            assert_eq!(store.lookup("room-b", "claude", Some(key)).unwrap().servers[0].token, "connected-mcp");
        }
        // Reload from disk in a fresh store (simulating restart).
        let reloaded = ToolInventoryStore::load(&dir);
        let found = reloaded.lookup("new-room", "claude", Some(key)).unwrap();
        assert_eq!(found.source, ToolInventorySource::Cached);
        assert_eq!(found.servers[0].token, "connected-mcp");
        assert!(found.checked_at_ms > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
