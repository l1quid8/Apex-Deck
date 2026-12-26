//! Separate from all daemon protocol transports and their trust classes.
use crate::ipc;
use apex_host::Host;
use std::{os::unix::fs::FileTypeExt, path::Path, sync::Arc};
use tokio::task::JoinSet;

pub(crate) struct Listener {
    task: tokio::task::JoinHandle<()>,
    path: std::path::PathBuf,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

// The packaged stable LaunchAgent alone owns cold start. Never create a
// Preview endpoint in a development daemon or an unrelated signed CLI.
#[cfg(not(feature = "apexdriver-dev"))]
fn owns_endpoint(_data: &Path) -> bool {
    !apex_provenance::channel::NIGHTLY &&
       std::env::current_exe().is_ok_and(|exe| exe == Path::new("/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app/Contents/Resources/bin/apex-daemon"))
}

// The dev build: only apex-daemon-dev, and only on its own Dev-HMR data.
#[cfg(feature = "apexdriver-dev")]
fn owns_endpoint(data: &Path) -> bool {
    crate::dev_hmr::enabled() && apex_host::dev_hmr::is_dev_hmr_path(data)
}

pub(crate) fn listen(data: &Path, host: Arc<Host>) -> Option<Listener> {
    if !owns_endpoint(data) {
        return None;
    }
    let path = data.join("driver.sock");
    if path.as_os_str().len() > 100 {
        return None;
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() {
            return None;
        }
        std::fs::remove_file(&path).ok()?;
    }
    let mut socket = ipc::listen(&path).ok()?;
    let task = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                Some(_) = clients.join_next(), if !clients.is_empty() => {},
                accepted = socket.accept() => match accepted {
                    Ok(stream) if clients.len() < 8 => {
                        let host = host.clone();
                        clients.spawn(async move { host.serve_driver_preview(stream).await });
                    }
                    Ok(_) => {},
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                },
            }
        }
    });
    Some(Listener { task, path })
}

#[cfg(all(test, feature = "apexdriver-dev"))]
mod tests {
    /// The endpoint belongs to apex-daemon-dev on its own data. Any other binary built with the
    /// feature, this test included, and any other folder get none.
    #[test]
    fn no_endpoint_outside_the_dev_backend_and_its_data() {
        let data = std::env::temp_dir().join(format!("apex-driver-dev-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        assert!(!super::owns_endpoint(&data));
        crate::dev_hmr::enable_for_this_process();
        assert!(!super::owns_endpoint(&data));
        std::fs::remove_dir_all(data).unwrap();
    }
}
