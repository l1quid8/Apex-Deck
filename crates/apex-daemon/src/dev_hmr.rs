//! Opt-in for the debug-only `apex-daemon-dev` binary only. The production
//! `apex-daemon` binary never calls this, and no environment variable, CLI
//! option or RPC does either.

#[cfg(all(not(debug_assertions), feature = "dev-hmr"))]
compile_error!("apex-daemon feature `dev-hmr` is debug-only and must never be enabled in release builds.");

use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn enable_for_this_process() {
    ENABLED.store(true, Ordering::SeqCst);
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}
