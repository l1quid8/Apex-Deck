//! macOS kills a process that closes or replaces a guarded descriptor. System
//! libraries guard some of theirs, and a forked child inherits them, so the
//! gate an agent starts behind must leave every descriptor it doesn't own.
//! This has its own file because it fills the low descriptors of its process.
#![cfg(target_os = "macos")]

use std::os::fd::RawFd;

unsafe extern "C" {
    fn guarded_open_np(path: *const libc::c_char, guard: *const u64, guardflags: u32, flags: libc::c_int, ...) -> RawFd;
}
const GUARD_CLOSE: u32 = 1;
const GUARD_DUP: u32 = 2;

#[test]
fn an_agent_starts_while_a_system_library_holds_a_low_descriptor() {
    let guard = 0x6170_6578_u64;
    let mut held = Vec::new();
    while held.last().is_none_or(|fd| *fd < 12) {
        // SAFETY: opens /dev/null under a guard this process keeps until it ends.
        let fd = unsafe { guarded_open_np(c"/dev/null".as_ptr(), &guard, GUARD_CLOSE | GUARD_DUP, libc::O_RDONLY | libc::O_CLOEXEC) };
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        held.push(fd);
    }
    assert!(held.contains(&3), "3 was taken before the test began: {held:?}");

    let folder = std::env::temp_dir().join(format!("apex-deck-start-gate-{}", std::process::id()));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (status, said) = runtime.block_on(async {
        let mut command = tokio::process::Command::new("/bin/sh");
        // The gate's own descriptor is closed again before the program runs.
        command.args(["-c", "read line; echo \"got $line\"; ls /dev/fd | wc -l"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut child = apex_adapters::OwnedProcessRegistry::new(Some(folder.clone())).spawn(&mut command).unwrap();
        tokio::io::AsyncWriteExt::write_all(child.stdin.as_mut().unwrap(), b"hello\n").await.unwrap();
        let mut said = String::new();
        tokio::io::AsyncReadExt::read_to_string(child.stdout.as_mut().unwrap(), &mut said).await.unwrap();
        (child.wait().await.unwrap(), said)
    });
    let _ = std::fs::remove_dir_all(&folder);
    assert!(status.success(), "{status}: {said}");
    assert!(said.starts_with("got hello\n"), "{said}");
}
