//! Stamps this helper with the release channel it belongs to.
//!
//! The pipe name and daemon filename are derived from the same identity
//! table the Electron app and the daemon use, so a Nightly helper can never
//! answer a stable daemon, and a stable helper never answers Nightly. An unknown channel fails the build.

fn main() {
    println!("cargo:rerun-if-env-changed=APEX_CHANNEL");
    println!("cargo:rerun-if-changed=../../desktop/channels.json");
    let requested = std::env::var("APEX_CHANNEL").unwrap_or_else(|_| "stable".into());
    let channel = match requested.as_str() {
        "stable" => "stable",
        "nightly" => "nightly",
        other => panic!("APEX_CHANNEL must be stable or nightly, not {other}"),
    };
    let table: serde_json::Value =
        serde_json::from_str(include_str!("../../desktop/channels.json")).expect("channels.json");
    let identity = &table[channel];
    let helper_id = identity["HELPER_ID"].as_str().expect("HELPER_ID");
    let daemon = identity["WINDOWS_DAEMON"].as_str().expect("WINDOWS_DAEMON");
    println!("cargo:rustc-env=APEX_HELPER_CHANNEL={channel}");
    println!("cargo:rustc-env=APEX_HELPER_PIPE={helper_id}");
    println!("cargo:rustc-env=APEX_WINDOWS_DAEMON={daemon}");
}
