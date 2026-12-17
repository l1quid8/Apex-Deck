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

pub(crate) fn listen(data: &Path, host: Arc<Host>) -> Option<Listener> {
    // The packaged stable LaunchAgent alone owns cold start. Never create a
    // Preview endpoint in a development daemon or an unrelated signed CLI.
    if apex_provenance::channel::NIGHTLY ||
       std::env::current_exe().ok()? != Path::new("/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app/Contents/Resources/bin/apex-daemon") {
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
