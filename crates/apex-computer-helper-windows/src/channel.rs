use sha2::{Digest, Sha256};

pub const CHANNEL: &str = if cfg!(feature = "dev-computer-use") {
    "dev"
} else {
    env!("APEX_HELPER_CHANNEL")
};
pub const DAEMON: &str = if cfg!(feature = "dev-computer-use") {
    "apex-daemon-dev.exe"
} else {
    env!("APEX_WINDOWS_DAEMON")
};

pub fn pipe_name(token: &str) -> String {
    format!(
        r"\\.\pipe\{}-{}-{:x}",
        env!("APEX_HELPER_PIPE"),
        CHANNEL,
        Sha256::digest(token.as_bytes())
    )
}

#[test]
fn independent_turns_never_share_a_pipe_or_expose_the_token() {
    let token = "abcd".repeat(16);
    assert_ne!(pipe_name(&token), pipe_name(&"1".repeat(64)));
    assert!(!pipe_name(&token).contains(&token));
}
