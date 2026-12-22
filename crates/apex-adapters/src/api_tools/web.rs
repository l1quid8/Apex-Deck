//! Reading a web page: fetched, and turned into plain text when it is HTML.

use std::sync::OnceLock;
use std::time::Duration;

use futures::StreamExt;
use regex::Regex;

/// Largest body read from a page.
const BODY_MAX: usize = 5 * 1024 * 1024;

/// Fetch `url` and give back what it says as text, with the address it
/// ended at, its status and its type.
pub(crate) async fn fetch(url: &str) -> Result<String, String> {
    fetch_with(url, false).await
}

/// `fetch` for an address nobody approved one by one: only the public
/// internet, on the first request and on every redirect. Deck runs inside the
/// person's network, so routers, local services and cloud metadata are refused.
pub async fn fetch_public_page(url: &str) -> Result<String, String> {
    fetch_with(url, true).await
}

/// Refuses names that lead anywhere but the public internet. The addresses
/// checked are the ones connected to, so a name can't change in between.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.is_empty() || !found.iter().all(|addr| is_public(addr.ip())) {
                return Err("that address is on a private network".into());
            }
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// An address written as numbers never reaches the resolver.
fn literal_is_public(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']');
    !host.is_empty() && host.parse().map_or(true, is_public)
}

fn is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0 || a == 10 || a == 127 || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && (b == 168 || (b == 0 && (c == 0 || c == 2)) || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        // Only global unicast, without the ranges that wrap an IPv4 address.
        IpAddr::V6(ip) => {
            let s = ip.segments();
            (s[0] & 0xe000) == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}

async fn fetch_with(url: &str, public_only: bool) -> Result<String, String> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|e| format!("That isn't a valid address: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https addresses can be fetched.".into());
    }
    let mut client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(concat!("ApexDeck/", env!("CARGO_PKG_VERSION")));
    if public_only {
        if !literal_is_public(&parsed) {
            return Err("That address is on a private network.".into());
        }
        // A proxy would look the name up itself, past the check.
        client = client.no_proxy().dns_resolver(std::sync::Arc::new(PublicOnly)).redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if !matches!(attempt.url().scheme(), "http" | "https") || !literal_is_public(attempt.url()) {
                attempt.error("it redirects to a private address")
            } else {
                attempt.follow()
            }
        }));
    }
    let client = client
        .build()
        .map_err(|e| format!("Couldn't set up the request: {e}"))?;
    let response = client.get(parsed).send().await.map_err(|e| format!("Couldn't fetch {url}: {e}"))?;
    let status = response.status();
    let final_url = response.url().to_string();
    let kind = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut body = Vec::new();
    let mut cut = false;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("The page stopped loading: {e}"))?;
        let room = BODY_MAX - body.len();
        if chunk.len() > room {
            body.extend_from_slice(&chunk[..room]);
            cut = true;
            break;
        }
        body.extend_from_slice(&chunk);
    }
    let textual = kind.is_empty()
        || kind.starts_with("text/")
        || ["json", "xml", "javascript", "yaml", "csv", "markdown"].iter().any(|t| kind.contains(t));
    let content = if !textual || body.contains(&0) {
        format!("(binary content, {} bytes, not shown)", body.len())
    } else {
        let raw = String::from_utf8_lossy(&body);
        if kind.contains("html") || (kind.is_empty() && raw.trim_start().starts_with('<')) {
            html_to_text(&raw)
        } else {
            raw.into_owned()
        }
    };
    let mut out = format!("URL: {final_url}\nStatus: {status}\nType: {}\n\n{content}", if kind.is_empty() { "unknown" } else { &kind });
    if cut {
        out.push_str("\n\n(the page was larger than 5 MB; only the start was read)");
    }
    Ok(out)
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

/// Readable text from HTML: scripts, styles and tags removed, block ends
/// turned into line breaks, entities decoded and blank runs collapsed.
pub(crate) fn html_to_text(html: &str) -> String {
    static HIDDEN: OnceLock<Regex> = OnceLock::new();
    static COMMENT: OnceLock<Regex> = OnceLock::new();
    static BREAK: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static ENTITY: OnceLock<Regex> = OnceLock::new();
    static SPACES: OnceLock<Regex> = OnceLock::new();
    static BLANKS: OnceLock<Regex> = OnceLock::new();
    let text = re(&HIDDEN, r"(?is)<(script|style|noscript|svg|template|head)\b.*?</(script|style|noscript|svg|template|head)\s*>").replace_all(html, " ");
    let text = re(&COMMENT, r"(?s)<!--.*?-->").replace_all(&text, " ");
    let text = re(&BREAK, r"(?i)<\s*(br|/p|/div|/li|/tr|/h[1-6]|/section|/article|/header|/footer|/table|/ul|/ol|/pre|/blockquote|hr)\b[^>]*>").replace_all(&text, "\n");
    let text = re(&TAG, r"(?s)<[^>]*>").replace_all(&text, "");
    let text = re(&ENTITY, r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").replace_all(&text, |caps: &regex::Captures| {
        let name = &caps[1];
        let decoded = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(String::from)
        } else if let Some(dec) = name.strip_prefix('#') {
            dec.parse::<u32>().ok().and_then(char::from_u32).map(String::from)
        } else {
            match name {
                "amp" => Some("&".into()),
                "lt" => Some("<".into()),
                "gt" => Some(">".into()),
                "quot" => Some("\"".into()),
                "apos" => Some("'".into()),
                "nbsp" => Some(" ".into()),
                "mdash" => Some("\u{2014}".into()),
                "ndash" => Some("\u{2013}".into()),
                "hellip" => Some("\u{2026}".into()),
                "copy" => Some("\u{a9}".into()),
                _ => None,
            }
        };
        decoded.unwrap_or_else(|| caps[0].to_string())
    });
    let text = re(&SPACES, r"[ \t\r\f\v]+").replace_all(&text, " ");
    let text: String = text.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    re(&BLANKS, r"\n{3,}").replace_all(&text, "\n\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::{fetch_public_page, html_to_text, is_public, literal_is_public};

    #[tokio::test]
    async fn private_addresses_are_refused_however_they_are_written() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.100.1.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "172.32.0.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        // The URL parser turns odd spellings into plain ones first.
        for url in ["http://2130706433/", "http://0x7f.1/", "http://[::ffff:7f00:1]/"] {
            assert!(!literal_is_public(&url.parse().unwrap()), "{url}");
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(fetch_public_page(&format!("http://127.0.0.1:{port}/")).await.is_err());
        assert!(fetch_public_page(&format!("http://localhost:{port}/")).await.is_err());
        assert!(fetch_public_page("file:///etc/passwd").await.is_err());
        let connected = tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept()).await;
        assert!(connected.is_err(), "nothing was sent to the local server");
    }

    #[test]
    fn html_becomes_readable_text() {
        let html = "<html><head><title>T</title><style>p{color:red}</style></head><body><h1>Hello &amp; welcome</h1><script>var x=1;</script><p>One<br>Two&nbsp;&#x41;&#66;</p><!-- note --><ul><li>a</li><li>b</li></ul></body></html>";
        assert_eq!(html_to_text(html), "Hello & welcome\nOne\nTwo AB\na\nb");
    }
}
