//! Debug-only unprivileged Dev HMR daemon for `npm run desktop:dev`.
//!
//! Strictly restricted by `apex_host::dev_hmr::unprivileged_host` to the
//! dedicated `~/Library/Application Support/Apex Deck Test Data/Dev-HMR`
//! directory and non-protected project-room commands. Never built in release
//! mode and never packaged.

#[cfg(not(debug_assertions))]
compile_error!("apex-daemon-dev is debug-only and must never be built in release mode.");

#[cfg(feature = "remote")]
mod remote_client;

fn main() {
    #[cfg(feature = "remote")]
    if remote_client::handle_invocation() {
        return;
    }
    apex_daemon::dev_hmr::enable_for_this_process();
    apex_daemon::entry::run();
}
