//! This machine's auto-compact preference (apex-core `auto_compact`).
//! Saved in settings.json alongside the other machine settings, so a change
//! from any client applies to the next turn and reaches every client through
//! the usual settings event.
use super::*;
use apex_core::auto_compact::{auto_compact_enabled, SETTING};
use apex_core::{AutoCompactHook, Participant, Room};
use std::sync::atomic::AtomicBool;

/// Whether Deck compacts overflowing context and retries mid-turn.
#[derive(Default)]
pub(crate) struct AutoCompact {
    enabled: AtomicBool,
}

impl AutoCompact {
    pub(crate) fn new(settings: Option<&serde_json::Value>) -> Self {
        Self {
            enabled: AtomicBool::new(auto_compact_enabled(settings)),
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Follow a settings save, whichever client made it.
    pub(crate) fn follow_settings(&self, settings: &serde_json::Value) {
        self.enabled
            .store(auto_compact_enabled(Some(settings)), Ordering::SeqCst);
    }
}

/// Supplies ordered read-only summarizers for automatic mid-turn compaction.
pub(crate) struct RoomCompactHook {
    pub(crate) host: std::sync::Weak<Host>,
    pub(crate) thread: String,
}

impl AutoCompactHook for RoomCompactHook {
    fn summarizers(&self, room: &Room) -> Vec<Arc<dyn Participant>> {
        let Some(host) = self.host.upgrade() else {
            return Vec::new();
        };
        let Ok(context) = host.room_context(&self.thread) else {
            return Vec::new();
        };
        let candidates = room.summarizers();
        if candidates.is_empty() {
            return Vec::new();
        }
        let chat_room = room.kind().is_chat();
        let (preferred, fallback): (Vec<_>, Vec<_>) = candidates.into_iter().partition(|c| {
            apex_adapters::summarizer_preferred(c, context.path.as_deref(), chat_room)
        });
        let mut out = Vec::new();
        for mut config in preferred.into_iter().chain(fallback) {
            config.access = Access::Read;
            out.extend(apex_adapters::summarizer_attempts(config, &context, chat_room));
        }
        out
    }
}

impl Host {
    /// Patch this one machine preference without overwriting other clients' settings.
    pub fn settings_auto_compact_set(&self, enabled: bool) -> Result<serde_json::Value, String> {
        let _write = self.settings_write.lock().unwrap();
        let mut settings = self
            .settings_load()?
            .unwrap_or_else(|| serde_json::json!({}));
        settings[SETTING] = serde_json::json!(enabled);
        self.save_settings_locked(settings)?;
        Ok(serde_json::json!({ "enabled": enabled }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_defaults_off_saves_and_survives_older_clients() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let data =
            std::env::temp_dir().join(format!("apex-host-auto-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        assert!(!host.auto_compact.enabled());
        assert_eq!(
            host.settings_auto_compact_set(true).unwrap(),
            serde_json::json!({ "enabled": true })
        );
        assert!(host.auto_compact.enabled());
        assert!(auto_compact_enabled(host.store.settings().unwrap().as_ref()));
        // A client that does not know the key saves its settings: the flag stays.
        host.settings_save(serde_json::json!({ "confirmSteer": false }))
            .unwrap();
        assert!(host.auto_compact.enabled());
        assert!(auto_compact_enabled(host.store.settings().unwrap().as_ref()));
        host.settings_auto_compact_set(false).unwrap();
        assert!(!host.auto_compact.enabled());
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}
