//! This machine's Git preferences (apex-core `git_settings`). Saved in
//! settings.json like reply suggestions and telemetry layer, so a change from
//! any client applies to the next turn and reaches every client through the
//! usual settings event.
use super::*;
use apex_core::git_settings::{agents_open_pull_requests, SETTING};
use std::sync::atomic::AtomicBool;

/// Whether Full-access agents are told to open pull requests themselves.
#[derive(Default)]
pub(crate) struct GitSettings {
    agents_open_pull_requests: AtomicBool,
}

impl GitSettings {
    pub(crate) fn new(settings: Option<&serde_json::Value>) -> Self {
        Self {
            agents_open_pull_requests: AtomicBool::new(agents_open_pull_requests(settings)),
        }
    }

    pub(crate) fn agents_open_pull_requests(&self) -> bool {
        self.agents_open_pull_requests.load(Ordering::SeqCst)
    }

    /// Follow a settings save, whichever client made it.
    pub(crate) fn follow_settings(&self, settings: &serde_json::Value) {
        self.agents_open_pull_requests
            .store(agents_open_pull_requests(Some(settings)), Ordering::SeqCst);
    }
}

impl Host {
    /// Patch this one machine preference without overwriting other clients' settings.
    pub fn settings_agents_open_pull_requests_set(
        &self,
        enabled: bool,
    ) -> Result<serde_json::Value, String> {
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
            std::env::temp_dir().join(format!("apex-host-git-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        assert!(!host.git_settings.agents_open_pull_requests());
        assert_eq!(
            host.settings_agents_open_pull_requests_set(true).unwrap(),
            serde_json::json!({ "enabled": true })
        );
        assert!(host.git_settings.agents_open_pull_requests());
        assert!(agents_open_pull_requests(
            host.store.settings().unwrap().as_ref()
        ));
        // A client that does not know the key saves its settings: the flag stays.
        host.settings_save(serde_json::json!({ "confirmSteer": false }))
            .unwrap();
        assert!(host.git_settings.agents_open_pull_requests());
        assert!(agents_open_pull_requests(
            host.store.settings().unwrap().as_ref()
        ));
        host.settings_agents_open_pull_requests_set(false).unwrap();
        assert!(!host.git_settings.agents_open_pull_requests());
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}
