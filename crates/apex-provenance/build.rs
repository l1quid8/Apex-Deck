fn main() {
    println!("cargo:rerun-if-env-changed=APEX_CHANNEL");
    let channel = std::env::var_os("APEX_CHANNEL").unwrap_or_else(|| "stable".into());
    let channel = channel.to_str().expect("APEX_CHANNEL must be stable or nightly");
    let dev_test = channel == "dev-test";
    if dev_test {
        assert_eq!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("macos"));
        assert_eq!(std::env::var("PROFILE").as_deref(), Ok("debug"));
    }
    let channel = if dev_test { "stable" } else { channel };
    assert!(matches!(channel, "stable" | "nightly"), "Invalid APEX_CHANNEL");
    println!("cargo:rerun-if-changed=../../desktop/channels.json");
    let table: serde_json::Value = serde_json::from_str(include_str!("../../desktop/channels.json")).unwrap();
    let mut source = format!("pub const NIGHTLY: bool = {};\n", channel == "nightly");
    for (name, value) in table[channel].as_object().unwrap() {
        let identity = match (dev_test, name.as_str()) {
            (true, "DOMAIN") => "apex-provenance-dev-test-v1",
            (true, "MAC_ROOT") => "/Library/Application Support/Apex Deck Dev Test Provenance",
            (true, "MAC_SOCKET") => "/var/run/dev.apexdeck.provenance.dev-test.sock",
            (true, "MAC_SERVICE") => "dev.apexdeck.provenance.dev-test",
            _ => value.as_str().unwrap(),
        };
        source.push_str(&format!("pub const {name}: &str = {:?};\n", identity));
    }
    let other = if channel == "nightly" { "stable" } else { "nightly" };
    source.push_str(&format!(
        "pub const LINUX_OTHER_ROOT: &str = {:?};\n",
        table[other]["LINUX_ROOT"].as_str().unwrap()
    ));
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("channel.rs"), source).unwrap();
    // The production Linux trust roots are reviewed source, never build input.
    println!("cargo:rerun-if-changed=linux-publisher-keys.json");
    let keys: serde_json::Value = serde_json::from_str(include_str!("linux-publisher-keys.json")).unwrap();
    let keys: Vec<&str> = keys[channel]
        .as_array()
        .expect("linux-publisher-keys.json needs a list per channel")
        .iter()
        .map(|key| key.as_str().expect("publisher keys are strings"))
        .collect();
    for key in &keys {
        // 32 bytes in base64: 43 data characters then exactly one '='.
        let (data, pad) = key.split_at(key.len().min(43));
        assert!(data.len() == 43 && pad == "=" && data.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/'), "Invalid Linux publisher key encoding: {key}");
    }
    println!("cargo:rustc-env=APEX_LINUX_PUBLISHER_TRUST_ROOTS={}", keys.join(","));
    println!("cargo:rerun-if-env-changed=APEX_LINUX_EVALUATION_PUBLIC_KEY");
    if std::env::var_os("CARGO_FEATURE_LINUX_EVALUATION_VERIFIER").is_some() {
        let key = std::env::var("APEX_LINUX_EVALUATION_PUBLIC_KEY")
            .expect("Evaluation verifier requires an independently provisioned build-time public key");
        assert!(key.len() == 44 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)), "Invalid evaluation public key encoding");
        println!("cargo:rustc-env=APEX_LINUX_EVALUATION_TRUST_ROOT={key}");
    }
    println!("cargo:rerun-if-changed=native/peer.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let full_dev = std::env::var_os("CARGO_FEATURE_DRIVER_FULL_DEV").is_some()
            && std::env::var("PROFILE").as_deref() == Ok("debug");
        cc::Build::new()
            .file("native/peer.m")
            .define("APEXDRIVER_PREVIEW", if std::env::var_os("CARGO_FEATURE_APEXDRIVER_PREVIEW").is_some() { "1" } else { "0" })
            .define("APEX_DRIVER_FULL_DEV", if full_dev { "1" } else { "0" })
            .flag("-fobjc-arc")
            .compile("provenance_peer");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=bsm");
    }
}
