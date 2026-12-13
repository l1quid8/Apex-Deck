#![cfg(windows)]
//! Exercise real inherited stdio and a separately launched MCP relay without
//! a test-only bypass in the helper or input to any desktop application.
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[test]
fn daemon_relay_roundtrip() {
    let daemon = if cfg!(feature = "dev-computer-use") {
        "apex-daemon-dev.exe"
    } else {
        env!("APEX_WINDOWS_DAEMON")
    };
    let image = env::current_exe().unwrap();
    if image.file_name().unwrap() != daemon {
        let dir = env::temp_dir().join(format!("apex-helper-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let parent = dir.join(daemon);
        let helper = dir.join("apex-computer-helper-windows.exe");
        fs::copy(&image, &parent).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_apex-computer-helper-windows"), &helper).unwrap();
        // This process can claim the expected path in the introduction, but
        // its actual image is still the original test binary.
        let mut impostor = Command::new(&helper)
            .arg("--helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let channel = if cfg!(feature = "dev-computer-use") {
            "dev"
        } else {
            env!("APEX_HELPER_CHANNEL")
        };
        let forged = json!({"channel":channel,"turnToken":"00".repeat(32),"daemonPid":std::process::id(),"daemonImage":parent});
        let probe = json!({"jsonrpc":"2.0","id":1,"method":"unified/status"});
        writeln!(impostor.stdin.take().unwrap(), "{forged}\n{probe}").unwrap();
        let rejected = impostor.wait_with_output().unwrap();
        assert!(!rejected.status.success() && rejected.stdout.is_empty());
        let status = Command::new(&parent)
            .args(["--exact", "daemon_relay_roundtrip", "--nocapture"])
            .status()
            .unwrap();
        fs::remove_file(parent).unwrap();
        fs::remove_file(helper).unwrap();
        fs::remove_dir(dir).unwrap();
        assert!(status.success());
        return;
    }
    let helper = image.with_file_name("apex-computer-helper-windows.exe");
    let mut child = Command::new(&helper)
        .arg("--helper")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut control = child.stdin.take().unwrap();
    let channel = if cfg!(feature = "dev-computer-use") {
        "dev"
    } else {
        env!("APEX_HELPER_CHANNEL")
    };
    let mut nonce = [0u8; 32];
    getrandom::fill(&mut nonce).unwrap();
    let token: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
    let boot = json!({"channel":channel,"turnToken":token,"daemonPid":std::process::id(),"daemonImage":image});
    let request = json!({"jsonrpc":"2.0","id":1,"method":"unified/register-turn","params":{"enabled":true,"threadId":"room","participantId":"test","effectiveAccess":"read","assistantFullAccess":false,"promptFree":false,"skipAppPrompts":false,"turnToken":token}});
    writeln!(control, "{boot}\n{request}").unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["result"]["registered"],
        true
    );
    let relay = |thread: &str| {
        let mut process = Command::new(&helper)
            .stderr(Stdio::piped())
            .env("APEX_COMPUTER_THREAD_ID", thread)
            .env("APEX_COMPUTER_PARTICIPANT_ID", "test")
            .env("APEX_COMPUTER_TURN_TOKEN", &token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let request = json!({"jsonrpc":"2.0","id":4,"method":"tools/list"});
        writeln!(process.stdin.take().unwrap(), "{request}").unwrap();
        process.wait_with_output().unwrap()
    };
    assert!(!relay("other").status.success());
    let response = relay("room");
    assert!(response.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&response.stdout).unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    drop(control);
    assert!(child.wait().unwrap().success());
    assert!(!relay("room").status.success());
}
