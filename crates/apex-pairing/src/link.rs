use std::net::{Ipv4Addr, Ipv6Addr};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use serde::{Deserialize, Serialize};

/// The default relay for new pairings and hosts.
pub const RELAY: &str = "https://connect.apexdeck.ai/";
/// The previous official relay, kept accepted so existing hosts and paired
/// devices continue working across upgrades.
pub const LEGACY_RELAY: &str = "https://apex-terminal.xyz/";
/// Built-in official relays trusted without extra confirmation.
pub const OFFICIAL_RELAYS: &[&str] = &[RELAY, LEGACY_RELAY];

fn bad_ipv4(v4: Ipv4Addr) -> bool {
    v4.is_unspecified() || v4.is_loopback() || v4.is_link_local() || v4.is_broadcast() || v4.is_multicast()
}

fn bad_ipv6(v6: Ipv6Addr) -> bool {
    v6.is_unspecified()
        || v6.is_loopback()
        || v6.is_multicast()
        || v6.is_unicast_link_local()
        || v6.to_ipv4_mapped().is_some_and(bad_ipv4)
}

fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|p| *p != 0)
}

/// Validate and canonicalize a relay server URL (`https://<host>[:port]/`).
/// Rejects non-HTTPS schemes, credentials, paths, query/fragment components,
/// loopback/link-local/unspecified addresses, and single-label hostnames.
pub fn normalize_relay_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    let refuse = || format!("{trimmed:?} is not a valid relay URL; use https://host or https://host:port");
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.contains(['@', '?', '#', '\\'])
    {
        return Err(refuse());
    }
    let (scheme, after_scheme) = trimmed.split_once("://").ok_or_else(refuse)?;
    if !scheme.eq_ignore_ascii_case("https") || after_scheme.is_empty() {
        return Err(refuse());
    }
    let (authority, path) = match after_scheme.split_once('/') {
        Some((auth, rest)) => (auth, rest),
        None => (after_scheme, ""),
    };
    if authority.is_empty() || !path.is_empty() {
        return Err(refuse());
    }
    let (canonical_host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (addr_str, after_bracket) = rest.split_once(']').ok_or_else(refuse)?;
        let v6: Ipv6Addr = addr_str.parse().map_err(|_| refuse())?;
        if bad_ipv6(v6) {
            return Err(refuse());
        }
        let port = if after_bracket.is_empty() {
            None
        } else if let Some(p) = after_bracket.strip_prefix(':') {
            Some(parse_port(p).ok_or_else(refuse)?)
        } else {
            return Err(refuse());
        };
        (format!("[{v6}]"), port)
    } else {
        let (host_raw, port) = match authority.rsplit_once(':') {
            Some((h, p)) => {
                if h.contains(':') {
                    return Err(refuse());
                }
                (h, Some(parse_port(p).ok_or_else(refuse)?))
            }
            None => (authority, None),
        };
        if let Ok(v4) = host_raw.parse::<Ipv4Addr>() {
            if bad_ipv4(v4) {
                return Err(refuse());
            }
            (v4.to_string(), port)
        } else {
            let host = host_raw.strip_suffix('.').unwrap_or(host_raw).to_ascii_lowercase();
            let label_ok = |l: &str| {
                !l.is_empty()
                    && l.len() <= 63
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            let labels: Vec<&str> = host.split('.').collect();
            let last_is_number = labels.last().is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()));
            if host.is_empty()
                || host.len() > 253
                || labels.len() < 2
                || host == "localhost"
                || host.ends_with(".localhost")
                || !labels.iter().all(|l| label_ok(l))
                || last_is_number
            {
                return Err(refuse());
            }
            (host, port)
        }
    };
    Ok(match port {
        Some(p) if p != 443 => format!("https://{canonical_host}:{p}/"),
        _ => format!("https://{canonical_host}/"),
    })
}

/// Whether `url` normalizes to one of Apex Deck's built-in official relays.
pub fn is_official_relay(url: &str) -> bool {
    normalize_relay_url(url).is_ok_and(|canonical| OFFICIAL_RELAYS.contains(&canonical.as_str()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub v: u32,
    pub host: [u8; 32],
    pub name: String,
    pub relay: String,
    pub addrs: Vec<String>,
    pub inv: [u8; 16],
    pub secret: [u8; 32],
    pub exp: u64,
    /// `linux`, `macos` or `windows`. Blank in a link from an older machine.
    pub os: String,
}

const PREFIX: &str = "apexdeck://pair?p=";
const NIGHTLY_PREFIX: &str = "apexdeck-nightly://pair?p=";
const PREFIXES: &[&str] = &[PREFIX, NIGHTLY_PREFIX];
const SKEW_S: u64 = 120;

#[derive(Serialize, Deserialize)]
struct Wire {
    v: u32,
    host: String,
    name: String,
    relay: String,
    addrs: Vec<String>,
    inv: String,
    secret: String,
    exp: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    os: String,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex32(s: &str) -> Result<[u8; 32], String> {
    if s.len() != 64 || !s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("host must be 64 lowercase hex characters".into());
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn unb64<const N: usize>(field: &str, s: &str) -> Result<[u8; N], String> {
    let v = B64.decode(s).map_err(|_| format!("{field} is not valid base64"))?;
    v.try_into().map_err(|_| format!("{field} has the wrong length"))
}

impl Invite {
    pub fn to_link(&self) -> String {
        self.to_link_with_scheme("apexdeck")
    }

    pub fn to_link_with_scheme(&self, scheme: &str) -> String {
        let w = Wire {
            v: self.v,
            host: hex(&self.host),
            name: self.name.clone(),
            relay: self.relay.clone(),
            addrs: self.addrs.clone(),
            inv: B64.encode(self.inv),
            secret: B64.encode(self.secret),
            exp: self.exp,
            os: self.os.clone(),
        };
        let json = serde_json::to_vec(&w).expect("wire struct serializes");
        format!("{scheme}://pair?p={}", B64.encode(json))
    }

    pub fn parse_link(link: &str, now_s: u64) -> Result<Invite, String> {
        Self::parse_link_with_policy(link, now_s, false)
    }

    /// Parse a pairing link, also permitting a validated custom self-hosted
    /// `https://` relay URL (call only after explicit user confirmation).
    pub fn parse_link_allowing_custom_relay(link: &str, now_s: u64) -> Result<Invite, String> {
        Self::parse_link_with_policy(link, now_s, true)
    }

    fn parse_link_with_policy(link: &str, now_s: u64, allow_custom_relay: bool) -> Result<Invite, String> {
        let trimmed = link.trim();
        let p = PREFIXES
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
            .ok_or("not an Apex Deck pairing link")?;
        let raw = B64.decode(p).map_err(|_| "pairing link is not valid base64")?;
        let w: Wire = serde_json::from_slice(&raw).map_err(|e| format!("pairing link is malformed: {e}"))?;
        if w.v != 1 {
            return Err(format!("unsupported pairing link version {}", w.v));
        }
        let relay = normalize_relay_url(&w.relay).map_err(|_| "pairing link names an unknown relay".to_string())?;
        if !allow_custom_relay && !OFFICIAL_RELAYS.contains(&relay.as_str()) {
            return Err("pairing link names an unknown relay".into());
        }
        if now_s > w.exp.saturating_add(SKEW_S) {
            return Err("pairing link has expired".into());
        }
        Ok(Invite {
            v: w.v,
            host: unhex32(&w.host)?,
            name: w.name,
            relay,
            addrs: w.addrs,
            inv: unb64("inv", &w.inv)?,
            secret: unb64("secret", &w.secret)?,
            exp: w.exp,
            os: w.os,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite() -> Invite {
        Invite {
            v: 1,
            host: [0xab; 32],
            name: "Tyler's Mac Studio".into(),
            relay: RELAY.into(),
            addrs: vec!["192.168.50.14:41641".into()],
            inv: [7; 16],
            secret: [9; 32],
            exp: 1_000_000,
            os: "macos".into(),
        }
    }

    #[test]
    fn a_link_from_an_older_machine_has_no_os() {
        let l = json_with(|v| { v.as_object_mut().unwrap().remove("os"); });
        assert_eq!(Invite::parse_link(&l, 0).unwrap().os, "");
    }

    fn link_from(json: &str) -> String {
        format!("apexdeck://pair?p={}", B64.encode(json))
    }

    fn json_with(f: impl FnOnce(&mut serde_json::Value)) -> String {
        let l = invite().to_link();
        let raw = B64.decode(l.strip_prefix("apexdeck://pair?p=").unwrap()).unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        f(&mut v);
        link_from(&v.to_string())
    }

    #[test]
    fn round_trip() {
        let i = invite();
        let l = i.to_link();
        assert!(l.starts_with("apexdeck://pair?p="));
        assert_eq!(Invite::parse_link(&l, 1_000_000).unwrap(), i);
        let raw = B64.decode(l.strip_prefix("apexdeck://pair?p=").unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["host"], "ab".repeat(32));
    }

    #[test]
    fn rejects_bad_version() {
        assert!(Invite::parse_link(&json_with(|v| v["v"] = 2.into()), 0).is_err());
    }

    #[test]
    fn rejects_other_relay() {
        let l = json_with(|v| v["relay"] = "https://evil.example/".into());
        assert!(Invite::parse_link(&l, 0).is_err());
    }

    #[test]
    fn accepts_both_official_relays_and_opt_in_custom_relay() {
        assert_eq!(RELAY, "https://connect.apexdeck.ai/");
        assert_eq!(LEGACY_RELAY, "https://apex-terminal.xyz/");
        assert!(is_official_relay(RELAY));
        assert!(is_official_relay(LEGACY_RELAY));
        assert!(is_official_relay("https://CONNECT.ApexDeck.AI:443"));
        assert!(!is_official_relay("https://relay.selfhosted.example/"));

        let legacy = json_with(|v| v["relay"] = LEGACY_RELAY.into());
        assert_eq!(Invite::parse_link(&legacy, 0).unwrap().relay, LEGACY_RELAY);

        let custom = json_with(|v| v["relay"] = "https://Relay.SelfHosted.Example:8443".into());
        assert!(Invite::parse_link(&custom, 0).is_err());
        assert_eq!(
            Invite::parse_link_allowing_custom_relay(&custom, 0).unwrap().relay,
            "https://relay.selfhosted.example:8443/"
        );

        for bad in [
            "http://relay.example.com/",
            "https://localhost/",
            "https://a.localhost/",
            "https://127.0.0.1/",
            "https://169.254.169.254/",
            "https://0.0.0.0/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[fe80::1]/",
            "https://relay.example.com/path",
            "https://user@relay.example.com/",
            "https://relay.example.com/?q=1",
            "https://relay.example.com/#frag",
            "https://relay.example.com:0/",
            "https://relay.example.com:0443/",
            "https://foobar/",
            "https://0x7f000001/",
            "https://2130706433/",
            "https://0177.0.0.1/",
        ] {
            assert!(normalize_relay_url(bad).is_err(), "{bad:?} should be rejected");
            let l = json_with(|v| v["relay"] = bad.into());
            assert!(Invite::parse_link_allowing_custom_relay(&l, 0).is_err(), "{bad:?} should be rejected even with custom relay enabled");
        }
        assert_eq!(normalize_relay_url(" https://203.0.113.10:8443 ").unwrap(), "https://203.0.113.10:8443/");
        assert_eq!(normalize_relay_url("https://[2001:db8::1]:443/").unwrap(), "https://[2001:db8::1]/");
    }

    #[test]
    fn expiry_with_skew() {
        let l = invite().to_link();
        assert!(Invite::parse_link(&l, 1_000_120).is_ok());
        assert!(Invite::parse_link(&l, 1_000_121).is_err());
    }

    #[test]
    fn rejects_bad_base64_and_prefix() {
        assert!(Invite::parse_link("apexdeck://pair?p=!!!", 0).is_err());
        assert!(Invite::parse_link("https://pair?p=abc", 0).is_err());
        assert!(Invite::parse_link("apexdeck://pair", 0).is_err());
    }

    #[test]
    fn round_trip_nightly_scheme() {
        let i = invite();
        let l = i.to_link_with_scheme("apexdeck-nightly");
        assert!(l.starts_with("apexdeck-nightly://pair?p="));
        assert_eq!(Invite::parse_link(&l, 1_000_000).unwrap(), i);
        let other = i.to_link_with_scheme("apexdeck-other");
        assert!(Invite::parse_link(&other, 1_000_000).is_err());
    }

    #[test]
    fn rejects_bad_host_and_lengths() {
        assert!(Invite::parse_link(&json_with(|v| v["host"] = "abcd".into()), 0).is_err());
        assert!(Invite::parse_link(&json_with(|v| v["host"] = "zz".repeat(32).into()), 0).is_err());
        assert!(Invite::parse_link(&json_with(|v| v["inv"] = B64.encode([1u8; 15]).into()), 0).is_err());
        assert!(Invite::parse_link(&json_with(|v| v["secret"] = B64.encode([1u8; 31]).into()), 0).is_err());
    }
}
