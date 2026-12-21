//! This machine's Emoji Telemetry & Simplification mode (apex-core
//! `telemetry_layer`). Saved in settings.json like reply suggestions, so a
//! change from any client applies to the next turn and reaches every client
//! through the usual settings event.
use super::*;
use apex_core::telemetry_layer::{TelemetryLayerMode, SETTING};
use std::sync::atomic::AtomicU8;

/// The mode the next accepted batch carries.
#[derive(Default)]
pub(crate) struct TelemetryLayer {
    mode: AtomicU8,
}

impl TelemetryLayer {
    pub(crate) fn new(settings: Option<&serde_json::Value>) -> Self {
        Self { mode: AtomicU8::new(TelemetryLayerMode::from_settings(settings).code()) }
    }

    pub(crate) fn mode(&self) -> TelemetryLayerMode {
        TelemetryLayerMode::from_code(self.mode.load(Ordering::SeqCst))
    }

    /// Follow a settings save, whichever client made it.
    pub(crate) fn follow_settings(&self, settings: &serde_json::Value) {
        self.mode.store(TelemetryLayerMode::from_settings(Some(settings)).code(), Ordering::SeqCst);
    }
}

impl Host {
    /// Patch this one machine preference without overwriting other clients' settings.
    pub fn settings_telemetry_layer_set(&self, mode: TelemetryLayerMode) -> Result<serde_json::Value, String> {
        let _write = self.settings_write.lock().unwrap();
        let mut settings = self.settings_load()?.unwrap_or_else(|| serde_json::json!({}));
        settings[SETTING] = serde_json::json!(mode);
        self.save_settings_locked(settings)?;
        Ok(serde_json::json!({ "mode": mode }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_saved_followed_and_kept_by_older_clients() {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let data = std::env::temp_dir().join(format!("apex-host-telemetry-layer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        assert_eq!(host.telemetry_layer.mode(), TelemetryLayerMode::Off);
        assert_eq!(host.settings_telemetry_layer_set(TelemetryLayerMode::Full).unwrap(), serde_json::json!({ "mode": "full" }));
        assert_eq!(host.telemetry_layer.mode(), TelemetryLayerMode::Full);
        assert_eq!(TelemetryLayerMode::from_settings(host.store.settings().unwrap().as_ref()), TelemetryLayerMode::Full);
        // A client that does not know the key saves its settings: the mode stays.
        host.settings_save(serde_json::json!({ "confirmSteer": false })).unwrap();
        assert_eq!(host.telemetry_layer.mode(), TelemetryLayerMode::Full);
        host.settings_telemetry_layer_set(TelemetryLayerMode::Minimal).unwrap();
        assert_eq!(host.telemetry_layer.mode(), TelemetryLayerMode::Minimal);
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}
