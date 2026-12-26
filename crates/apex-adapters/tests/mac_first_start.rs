//! An agent can be the first thing a Mac starts while other threads are still
//! setting themselves up, as when Deck has just opened. Each try is a new
//! process, because the moment that matters happens once in each.
#![cfg(target_os = "macos")]

use std::sync::{atomic::{AtomicBool, Ordering}, Arc};

const TRY: &str = "APEX_FIRST_START_TRY";

unsafe extern "C" { fn notify_check(token: libc::c_int, check: *mut libc::c_int) -> u32; }

#[test]
fn the_first_program_survives_other_threads_starting_up() {
    if let Ok(number) = std::env::var(TRY) { return one_try(number.parse().unwrap()); }
    let mut lost = Vec::new();
    for number in 0..400 {
        let tried = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "the_first_program_survives_other_threads_starting_up", "--nocapture"])
            .env(TRY, number.to_string()).output().unwrap();
        if !tried.status.success() { lost.push((number, String::from_utf8_lossy(&tried.stderr).into_owned())); }
    }
    assert!(lost.is_empty(), "{} of 400 first programs were lost, such as {:?}", lost.len(), lost[0]);
}

/// Starts a program while another thread uses the notification library for the
/// first time, a little earlier or later in each try.
fn one_try(number: u32) {
    let go = Arc::new(AtomicBool::new(false));
    let folder = std::env::temp_dir().join(format!("apex-deck-first-start-{}", std::process::id()));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let other = std::thread::spawn({
        let go = go.clone();
        move || {
            while !go.load(Ordering::Acquire) { std::hint::spin_loop(); }
            for _ in 0..number * 40 { std::hint::spin_loop(); }
            let mut check = 0;
            // SAFETY: writes to a local number only, and token 0 is never ours.
            unsafe { notify_check(0, &mut check) };
        }
    });
    let status = runtime.block_on(async {
        let mut command = tokio::process::Command::new("/usr/bin/true");
        let registry = apex_adapters::OwnedProcessRegistry::new(Some(folder.clone()));
        go.store(true, Ordering::Release);
        let mut child = registry.spawn(&mut command).unwrap();
        child.wait().await.unwrap()
    });
    other.join().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert!(status.success(), "{status}");
}
