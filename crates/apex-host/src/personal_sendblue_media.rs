//! Inbound media attachments for the Sendblue (iMessage) bridge.
//!
//! Downloads `media_url` attachments sent by the verified owner over iMessage,
//! enforces SSRF / scheme / redirect / timeout / streaming-size limits, sniffs
//! file format by magic bytes (never trusting URL extension or `Content-Type`
//! alone), converts iPhone HEIC/HEIF photos to JPEG via `/usr/bin/sips` on
//! macOS, saves supported files through `Host::save_attachment`, and formats
//! the exact `Attached image:` / `Attached file:` markers the adapter and
//! transcript layers expect.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use crate::Host;

/// Matches `crates/apex-adapters/src/attachments.rs::MAX` (20 MB).
pub(crate) const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Cap for PDFs and plain-text / code / structured-text documents (10 MB).
pub(crate) const MAX_DOC_BYTES: usize = 10 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(target_os = "macos")]
const SIPS_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 5;

pub(crate) const UNSUPPORTED_MEDIA_NOTE: &str =
    "I can handle images (PNG/JPEG/GIF/WebP/HEIC) and PDF/text files up to 20 MB for now.";
pub(crate) const HEIC_UNAVAILABLE_NOTE: &str =
    "I couldn't convert that HEIC photo — please send it as PNG or JPEG.";

const SAFE_TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "json", "jsonl", "csv", "tsv", "log", "yaml", "yml", "toml", "xml",
    "html", "css", "rs", "py", "js", "ts", "tsx", "jsx", "sh", "sql", "c", "h", "cpp", "go",
    "swift", "kt", "java", "rb",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    File,
}

impl MediaKind {
    pub(crate) fn marker_prefix(self) -> &'static str {
        match self {
            MediaKind::Image => "Attached image: ",
            MediaKind::File => "Attached file: ",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedMedia {
    pub kind: MediaKind,
    pub path: String,
}

impl SavedMedia {
    pub(crate) fn marker_line(&self) -> String {
        format!("{}{}", self.kind.marker_prefix(), self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MediaError {
    /// Unsafe scheme, private/loopback/link-local host, or unsafe redirect target.
    UnsafeUrl(String),
    ///Unsupported format (video, audio, vCard, unknown binary) or oversized payload.
    Unsupported,
    /// HEIC/HEIF conversion failed or is unavailable on this OS.
    HeicConversionFailed,
    /// Network timeout, non-2xx HTTP status, or local attachment storage failure.
    DownloadFailed(String),
}

impl MediaError {
    /// The plain-text reply sent back when the message carried no caption text.
    pub(crate) fn standalone_reply(&self) -> &'static str {
        match self {
            MediaError::Unsupported => UNSUPPORTED_MEDIA_NOTE,
            MediaError::HeicConversionFailed => HEIC_UNAVAILABLE_NOTE,
            MediaError::UnsafeUrl(_) => {
                "I couldn't download that attachment because the media link wasn't a safe HTTPS address."
            }
            MediaError::DownloadFailed(_) => {
                "I couldn't download that attachment right now. Please try sending it again."
            }
        }
    }

    /// Brief inline note appended when the user also wrote caption text, so the
    /// typed message still reaches the assistant instead of vanishing.
    pub(crate) fn skipped_note(&self) -> &'static str {
        match self {
            MediaError::Unsupported => {
                "[Attachment skipped: only images (PNG/JPEG/GIF/WebP/HEIC up to 20 MB) and PDF/text files (up to 10 MB) are supported.]"
            }
            MediaError::HeicConversionFailed => {
                "[Attachment skipped: couldn't convert HEIC photo; please resend as PNG or JPEG.]"
            }
            MediaError::UnsafeUrl(_) => {
                "[Attachment skipped: media link failed safety checks.]"
            }
            MediaError::DownloadFailed(_) => {
                "[Attachment skipped: download timed out or failed.]"
            }
        }
    }
}

/// Combine optional caption text with an attachment marker or skipped-attachment
/// note while respecting `max_bytes` (`MAX_TEXT_BYTES`). Never splits a UTF-8
/// scalar value and never drops the trailing line when it fits on its own.
pub(crate) fn combine_caption_and_line(caption: &str, line: &str, max_bytes: usize) -> Result<String, String> {
    let caption = caption.trim();
    let line = line.trim();
    if line.len() > max_bytes {
        return Err("Attachment path exceeds message size limit.".into());
    }
    if caption.is_empty() {
        return Ok(line.to_owned());
    }
    if caption.len() + 1 + line.len() <= max_bytes {
        return Ok(format!("{caption}\n{line}"));
    }
    let ellipsis = '…';
    let overhead = 1 + line.len() + ellipsis.len_utf8();
    if overhead >= max_bytes {
        return Ok(line.to_owned());
    }
    let budget = max_bytes - overhead;
    let cut = caption
        .char_indices()
        .take_while(|(at, ch)| *at + ch.len_utf8() <= budget)
        .last()
        .map(|(at, ch)| at + ch.len_utf8())
        .unwrap_or(0);
    if cut == 0 {
        return Ok(line.to_owned());
    }
    Ok(format!("{}…\n{line}", caption[..cut].trim_end()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SniffedKind {
    Image(&'static str),
    Heic,
    Pdf,
    Text,
    Unsupported,
}

fn is_heif_ftyp(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    const HEIF_BRANDS: [&[u8; 4]; 8] = [
        b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs",
    ];
    const NON_HEIF_BRANDS: [&[u8; 4]; 8] = [
        b"mp41", b"mp42", b"isom", b"qt  ", b"M4V ", b"M4A ", b"avif", b"avis",
    ];
    let major = &bytes[8..12];
    if HEIF_BRANDS.iter().any(|brand| *brand == major) {
        return true;
    }
    if major != b"mif1" && major != b"msf1" {
        return false;
    }
    let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let box_end = if declared >= 16 {
        declared.min(bytes.len()).min(128)
    } else {
        bytes.len().min(128)
    };
    if box_end < 20 {
        return true;
    }
    let mut saw_heif = false;
    for chunk in bytes[16..box_end].chunks_exact(4) {
        if NON_HEIF_BRANDS.iter().any(|brand| *brand == chunk) {
            return false;
        }
        if HEIF_BRANDS.iter().any(|brand| *brand == chunk) || chunk == b"mif1" || chunk == b"msf1" {
            saw_heif = true;
        }
    }
    saw_heif || box_end == 16
}

fn looks_like_image_prefix(bytes: &[u8]) -> bool {
    matches!(
        bytes,
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..]
            | [0xff, 0xd8, 0xff, ..]
            | [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..]
    ) || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || is_heif_ftyp(bytes)
}

fn known_binary_non_text(bytes: &[u8]) -> bool {
    (bytes.len() >= 8 && &bytes[4..8] == b"ftyp")
        || bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(&[0x1f, 0x8b])
        || bytes.starts_with(b"ID3")
        || bytes.starts_with(&[0xff, 0xfb])
        || bytes.starts_with(&[0xff, 0xf3])
        || bytes.starts_with(b"OggS")
        || bytes.starts_with(b"fLaC")
        || bytes.starts_with(b"RIFF")
        || bytes.starts_with(b"caff")
        || bytes.starts_with(b"#!AMR")
        || bytes.starts_with(b"\x1a\x45\xdf\xa3")
        || bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"\x00asm")
}

fn is_vcard_metadata(url_ext: Option<&str>, content_type: Option<&str>) -> bool {
    if url_ext.is_some_and(|ext| ext.eq_ignore_ascii_case("vcf") || ext.eq_ignore_ascii_case("vcard")) {
        return true;
    }
    if let Some(ct) = content_type {
        let lower = ct.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        if lower == "text/vcard" || lower == "text/x-vcard" || lower.starts_with("audio/") || lower.starts_with("video/") {
            return true;
        }
    }
    false
}

/// Sniff payload bytes without trusting URL extension or `Content-Type` to
/// grant image/PDF handling.
pub(crate) fn sniff_bytes(bytes: &[u8], url_ext: Option<&str>, content_type: Option<&str>) -> SniffedKind {
    if bytes.is_empty() {
        return SniffedKind::Unsupported;
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return if bytes.len() <= MAX_IMAGE_BYTES {
            SniffedKind::Image("png")
        } else {
            SniffedKind::Unsupported
        };
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return if bytes.len() <= MAX_IMAGE_BYTES {
            SniffedKind::Image("jpg")
        } else {
            SniffedKind::Unsupported
        };
    }
    if matches!(bytes, [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..]) {
        return if bytes.len() <= MAX_IMAGE_BYTES {
            SniffedKind::Image("gif")
        } else {
            SniffedKind::Unsupported
        };
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return if bytes.len() <= MAX_IMAGE_BYTES {
            SniffedKind::Image("webp")
        } else {
            SniffedKind::Unsupported
        };
    }
    if is_heif_ftyp(bytes) {
        return if bytes.len() <= MAX_IMAGE_BYTES {
            SniffedKind::Heic
        } else {
            SniffedKind::Unsupported
        };
    }
    if bytes.starts_with(b"%PDF-") {
        return if bytes.len() <= MAX_DOC_BYTES {
            SniffedKind::Pdf
        } else {
            SniffedKind::Unsupported
        };
    }
    if bytes.len() > MAX_DOC_BYTES
        || known_binary_non_text(bytes)
        || is_vcard_metadata(url_ext, content_type)
    {
        return SniffedKind::Unsupported;
    }
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let Ok(text) = std::str::from_utf8(body) else {
        return SniffedKind::Unsupported;
    };
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return SniffedKind::Unsupported;
    }
    if trimmed.len() >= 11 && trimmed.as_bytes()[..11].eq_ignore_ascii_case(b"BEGIN:VCARD") {
        return SniffedKind::Unsupported;
    }
    if body.iter().any(|b| *b <= 0x08 || (0x0e..=0x1f).contains(b) || *b == 0x7f) {
        return SniffedKind::Unsupported;
    }
    SniffedKind::Text
}

fn is_safe_ipv4(ip: Ipv4Addr, allow_loopback: bool) -> bool {
    if ip.is_loopback() {
        return allow_loopback;
    }
    let octets = ip.octets();
    let cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
    let benchmark = octets[0] == 198 && (octets[1] & 0xfe) == 18;
    let ietf_protocol = octets[0] == 192 && octets[1] == 0 && octets[2] == 0;
    let reserved = (octets[0] & 0xf0) == 240;
    let this_net = octets[0] == 0;
    !(ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || cgnat
        || benchmark
        || ietf_protocol
        || reserved
        || this_net)
}

fn is_safe_ipv6(ip: Ipv6Addr, allow_loopback: bool) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_safe_ipv4(mapped, allow_loopback);
    }
    let seg = ip.segments();
    // NAT64 well-known prefix 64:ff9b::/96 embeds an IPv4 target in the low 32 bits.
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_safe_ipv4(embedded, allow_loopback);
    }
    if ip.is_loopback() {
        return allow_loopback;
    }
    let unique_local = (seg[0] & 0xfe00) == 0xfc00;
    let link_local = (seg[0] & 0xffc0) == 0xfe80;
    let documentation = seg[0] == 0x2001 && seg[1] == 0x0db8;
    !(ip.is_unspecified() || ip.is_multicast() || unique_local || link_local || documentation)
}

pub(crate) fn is_safe_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_safe_ipv4(v4, allow_loopback),
        IpAddr::V6(v6) => is_safe_ipv6(v6, allow_loopback),
    }
}

fn loopback_permitted_for(url: &reqwest::Url, api_base: &str) -> bool {
    if !crate::personal_sendblue::loopback(api_base) {
        return false;
    }
    #[cfg(test)]
    {
        let _ = url;
        true
    }
    #[cfg(not(test))]
    {
        let Ok(base) = reqwest::Url::parse(api_base) else {
            return false;
        };
        url.host_str() == base.host_str() && url.port_or_known_default() == base.port_or_known_default()
    }
}

/// Validate a `media_url` (or redirect target) before opening a socket.
/// Requires `https://` in production; `http://` is permitted only to loopback
/// when `api_base` itself is a loopback stand-in.
pub(crate) fn validate_media_url(raw: &str, api_base: &str) -> Result<(reqwest::Url, Option<IpAddr>), MediaError> {
    let url = reqwest::Url::parse(raw.trim())
        .map_err(|_| MediaError::UnsafeUrl("Media URL is not a valid URL.".into()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(MediaError::UnsafeUrl("Media URL must not include credentials.".into()));
    }
    let scheme = url.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(MediaError::UnsafeUrl("Media URL must use HTTPS.".into()));
    }
    let Some(raw_host) = url.host_str() else {
        return Err(MediaError::UnsafeUrl("Media URL has no host.".into()));
    };
    let allow_loopback = loopback_permitted_for(&url, api_base);
    let unbracketed = raw_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw_host);

    if raw_host.starts_with('[') || raw_host.ends_with(']') || unbracketed.contains(':') {
        let ipv6 = unbracketed
            .parse::<Ipv6Addr>()
            .map_err(|_| MediaError::UnsafeUrl("Media URL has an invalid IPv6 host.".into()))?;
        let ip = IpAddr::V6(ipv6);
        if !is_safe_ip(ip, allow_loopback) {
            return Err(MediaError::UnsafeUrl("Media URL points to a private or local address.".into()));
        }
        let target_is_loopback = ipv6.is_loopback() || ipv6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback());
        if scheme == "http" && !(allow_loopback && target_is_loopback) {
            return Err(MediaError::UnsafeUrl("Media URL must use HTTPS.".into()));
        }
        return Ok((url, Some(ip)));
    }

    if let Ok(ipv4) = unbracketed.parse::<Ipv4Addr>() {
        let ip = IpAddr::V4(ipv4);
        if !is_safe_ip(ip, allow_loopback) {
            return Err(MediaError::UnsafeUrl("Media URL points to a private or local address.".into()));
        }
        if scheme == "http" && !(allow_loopback && ipv4.is_loopback()) {
            return Err(MediaError::UnsafeUrl("Media URL must use HTTPS.".into()));
        }
        return Ok((url, Some(ip)));
    }

    let domain = unbracketed.trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.ends_with(".local")
        || domain.ends_with(".internal")
        || domain == "metadata.google.internal"
    {
        return Err(MediaError::UnsafeUrl("Media URL points to an internal host.".into()));
    }
    let is_localhost = domain == "localhost" || domain.ends_with(".localhost");
    if is_localhost && !allow_loopback {
        return Err(MediaError::UnsafeUrl("Media URL points to localhost.".into()));
    }
    if scheme == "http" && !(allow_loopback && is_localhost) {
        return Err(MediaError::UnsafeUrl("Media URL must use HTTPS.".into()));
    }
    Ok((url, None))
}

fn url_stem_and_ext(url: &reqwest::Url) -> (String, Option<String>) {
    let segment = url
        .path_segments()
        .and_then(|mut segments| segments.rfind(|part| !part.trim().is_empty()))
        .unwrap_or("attachment");
    let (raw_stem, raw_ext) = match segment.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e.to_ascii_lowercase())),
        _ => (segment, None),
    };
    let mut stem: String = raw_stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    stem = stem.trim_matches(['-', '_', '.']).chars().take(48).collect();
    if stem.is_empty() {
        stem = "attachment".to_owned();
    }
    let ext = raw_ext.filter(|e| e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    (stem, ext)
}

fn choose_text_extension(url_ext: Option<&str>, bytes: &[u8]) -> &'static str {
    if let Some(ext) = url_ext {
        if let Some(matched) = SAFE_TEXT_EXTENSIONS.iter().copied().find(|safe| safe.eq_ignore_ascii_case(ext)) {
            return matched;
        }
    }
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(body) {
        let trimmed = text.trim();
        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
        {
            return "json";
        }
    }
    "txt"
}

struct Downloaded {
    bytes: Vec<u8>,
    final_url: reqwest::Url,
    content_type: Option<String>,
}

async fn download_bounded(raw_url: &str, api_base: &str) -> Result<Downloaded, MediaError> {
    tokio::time::timeout(DOWNLOAD_TIMEOUT, download_inner(raw_url, api_base))
        .await
        .map_err(|_| MediaError::DownloadFailed("Attachment download timed out.".into()))?
}

async fn download_inner(raw_url: &str, api_base: &str) -> Result<Downloaded, MediaError> {
    let (mut current, mut literal_ip) = validate_media_url(raw_url, api_base)?;
    for hop in 0..=MAX_REDIRECTS {
        let allow_loopback = loopback_permitted_for(&current, api_base);
        let mut builder = reqwest::Client::builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .user_agent("apex-deck-assistant");

        if literal_ip.is_none() {
            let domain = current
                .host_str()
                .unwrap_or_default()
                .trim_end_matches('.')
                .to_string();
            let port = current.port_or_known_default().unwrap_or(443);
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((domain.as_str(), port))
                .await
                .map_err(|error| MediaError::DownloadFailed(format!("Could not resolve media host: {error}")))?
                .collect();
            if resolved.is_empty() {
                return Err(MediaError::DownloadFailed("Media host resolved to no addresses.".into()));
            }
            if resolved.iter().any(|addr| !is_safe_ip(addr.ip(), allow_loopback)) {
                return Err(MediaError::UnsafeUrl(
                    "Media host resolved to a private or local address.".into(),
                ));
            }
            builder = builder.resolve_to_addrs(&domain, &resolved);
        }

        let client = builder
            .build()
            .map_err(|error| MediaError::DownloadFailed(format!("Could not create HTTP client: {error}")))?;
        let mut response = client
            .get(current.clone())
            .send()
            .await
            .map_err(|error| MediaError::DownloadFailed(format!("Could not reach media URL: {error}")))?;

        let status = response.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(MediaError::UnsafeUrl("Media URL redirected too many times.".into()));
            }
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| MediaError::DownloadFailed("Redirect had no Location header.".into()))?;
            let next = current
                .join(location)
                .map_err(|_| MediaError::UnsafeUrl("Redirect target is not a valid URL.".into()))?;
            let (validated, next_ip) = validate_media_url(next.as_str(), api_base)?;
            current = validated;
            literal_ip = next_ip;
            continue;
        }
        if !status.is_success() {
            return Err(MediaError::DownloadFailed(format!(
                "Media server answered {}.",
                status.as_u16()
            )));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_IMAGE_BYTES as u64)
        {
            return Err(MediaError::Unsupported);
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);

        let mut bytes = Vec::new();
        let mut cap = MAX_IMAGE_BYTES;
        let mut cap_narrowed = false;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| MediaError::DownloadFailed(format!("Interrupted while reading attachment: {error}")))?
        {
            if bytes.len().saturating_add(chunk.len()) > cap {
                return Err(MediaError::Unsupported);
            }
            bytes.extend_from_slice(&chunk);
            if !cap_narrowed && bytes.len() >= 64 {
                cap_narrowed = true;
                if !looks_like_image_prefix(&bytes) {
                    cap = MAX_DOC_BYTES;
                    if bytes.len() > cap {
                        return Err(MediaError::Unsupported);
                    }
                }
            }
        }
        return Ok(Downloaded {
            bytes,
            final_url: current,
            content_type,
        });
    }
    Err(MediaError::UnsafeUrl("Media URL redirected too many times.".into()))
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
async fn convert_heic_to_jpeg(heic_bytes: &[u8]) -> Result<Vec<u8>, MediaError> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "apex-sendblue-heic-{}-{}-{}",
        std::process::id(),
        seq,
        crate::personal::now()
    ));
    std::fs::create_dir_all(&dir).map_err(|_| MediaError::HeicConversionFailed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let _cleanup = TempDirGuard(dir.clone());
    let input = dir.join("input.heic");
    let output = dir.join("output.jpg");
    std::fs::write(&input, heic_bytes).map_err(|_| MediaError::HeicConversionFailed)?;

    let mut command = tokio::process::Command::new("/usr/bin/sips");
    command
        .arg("-s")
        .arg("format")
        .arg("jpeg")
        .arg(&input)
        .arg("--out")
        .arg(&output)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let status = tokio::time::timeout(SIPS_TIMEOUT, command.status())
        .await
        .map_err(|_| MediaError::HeicConversionFailed)?
        .map_err(|_| MediaError::HeicConversionFailed)?;
    if !status.success() {
        return Err(MediaError::HeicConversionFailed);
    }
    let jpeg = std::fs::read(&output).map_err(|_| MediaError::HeicConversionFailed)?;
    if jpeg.is_empty() || jpeg.len() > MAX_IMAGE_BYTES || !jpeg.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(MediaError::HeicConversionFailed);
    }
    Ok(jpeg)
}

#[cfg(not(target_os = "macos"))]
async fn convert_heic_to_jpeg(_heic_bytes: &[u8]) -> Result<Vec<u8>, MediaError> {
    let _ = TempDirGuard;
    Err(MediaError::HeicConversionFailed)
}

/// Download `media_url`, validate safety + magic bytes, convert HEIC to JPEG on
/// macOS, and persist the file into `assistant_id`'s host attachment directory.
pub(crate) async fn ingest_media(
    host: &Host,
    assistant_id: &str,
    media_url: &str,
    api_base: &str,
) -> Result<SavedMedia, MediaError> {
    let downloaded = download_bounded(media_url, api_base).await?;
    let (stem, url_ext) = url_stem_and_ext(&downloaded.final_url);
    let sniffed = sniff_bytes(
        &downloaded.bytes,
        url_ext.as_deref(),
        downloaded.content_type.as_deref(),
    );
    let (kind, filename, bytes) = match sniffed {
        SniffedKind::Image(ext) => (
            MediaKind::Image,
            format!("{stem}.{ext}"),
            downloaded.bytes,
        ),
        SniffedKind::Heic => {
            let jpeg = convert_heic_to_jpeg(&downloaded.bytes).await?;
            (MediaKind::Image, format!("{stem}.jpg"), jpeg)
        }
        SniffedKind::Pdf => (
            MediaKind::File,
            format!("{stem}.pdf"),
            downloaded.bytes,
        ),
        SniffedKind::Text => {
            let ext = choose_text_extension(url_ext.as_deref(), &downloaded.bytes);
            (MediaKind::File, format!("{stem}.{ext}"), downloaded.bytes)
        }
        SniffedKind::Unsupported => return Err(MediaError::Unsupported),
    };
    let path = host
        .save_attachment(assistant_id, &filename, &bytes)
        .map_err(MediaError::DownloadFailed)?;
    Ok(SavedMedia { kind, path })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const PROD_BASE: &str = "https://api.sendblue.co";

    #[test]
    fn ssrf_validator_rejects_non_https_private_loopback_cgnat_and_metadata_targets() {
        // Valid public HTTPS targets pass.
        assert!(validate_media_url("https://storage.googleapis.com/sendblue/a.png?sig=1", PROD_BASE).is_ok());
        assert!(validate_media_url("https://93.184.216.34/pic.jpg", PROD_BASE).is_ok());

        // Unsafe schemes, credentials, and private/local hosts fail closed in production.
        for bad in [
            "http://storage.googleapis.com/sendblue/a.png",
            "http://127.0.0.1:8080/a.png",
            "https://127.0.0.1:8080/a.png",
            "https://localhost/a.png",
            "https://sub.localhost/a.png",
            "https://printer.local/a.png",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://10.0.0.1/a.png",
            "https://172.16.5.4/a.png",
            "https://192.168.1.10/a.png",
            "https://100.64.12.1/a.png",
            "https://169.254.169.254/latest/meta-data/",
            "https://0.0.0.0/a.png",
            "https://0x7f000001/a.png",
            "https://[::1]/a.png",
            "https://[::]/a.png",
            "https://[::ffff:127.0.0.1]/a.png",
            "https://[::ffff:169.254.169.254]/a.png",
            "https://[64:ff9b::a00:1]/a.png",
            "https://[fc00::1]/a.png",
            "https://[fe80::1]/a.png",
            "https://user:pass@storage.googleapis.com/a.png",
            "file:///etc/passwd",
            "ftp://example.com/a.png",
        ] {
            assert!(
                matches!(validate_media_url(bad, PROD_BASE), Err(MediaError::UnsafeUrl(_))),
                "expected {bad} to be rejected in production"
            );
        }

        // Loopback stand-in still rejects non-loopback HTTP and private/metadata IPs.
        let local_base = "http://127.0.0.1:9123";
        assert!(validate_media_url("http://127.0.0.1:9123/a.png", local_base).is_ok());
        for still_bad in [
            "http://example.com/a.png",
            "https://10.0.0.1/a.png",
            "http://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/a.png",
        ] {
            assert!(
                matches!(validate_media_url(still_bad, local_base), Err(MediaError::UnsafeUrl(_))),
                "expected {still_bad} to remain rejected even under loopback test base"
            );
        }
    }

    #[test]
    fn magic_byte_sniffer_ignores_spoofed_extensions_and_rejects_vcards_and_videos() {
        // PDF named `.png` with `image/png` Content-Type is still sniffed as PDF, not image.
        assert_eq!(
            sniff_bytes(b"%PDF-1.5\n%%EOF", Some("png"), Some("image/png")),
            SniffedKind::Pdf
        );
        // HEIC/HEIF `ftyp` brands vs MP4/QuickTime `ftyp` brands.
        assert_eq!(
            sniff_bytes(b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00heicmif1", None, None),
            SniffedKind::Heic
        );
        assert_eq!(
            sniff_bytes(b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00mif1heic", None, None),
            SniffedKind::Heic
        );
        assert_eq!(
            sniff_bytes(b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom", None, None),
            SniffedKind::Unsupported
        );
        assert_eq!(
            sniff_bytes(b"\x00\x00\x00\x14ftypqt  \x00\x00\x00\x00qt  ", None, None),
            SniffedKind::Unsupported
        );
        // vCard is valid UTF-8 but must be rejected as unsupported contact card.
        assert_eq!(
            sniff_bytes(b"BEGIN:VCARD\nVERSION:3.0\nFN:Test\nEND:VCARD\n", Some("txt"), Some("text/plain")),
            SniffedKind::Unsupported
        );
        // UTF-8 JSON / CSV / code pass; NUL-bearing binary fails.
        assert_eq!(sniff_bytes(b"{\"ok\": true}\n", None, None), SniffedKind::Text);
        assert_eq!(sniff_bytes(b"a,b,c\n1,2,3\n", Some("csv"), None), SniffedKind::Text);
        assert_eq!(sniff_bytes(b"hello\x00world", Some("txt"), None), SniffedKind::Unsupported);
    }

    #[test]
    fn caption_and_marker_clamp_cleanly_at_utf8_boundaries() {
        let marker = "Attached image: /tmp/shot.png";
        assert_eq!(
            combine_caption_and_line("", marker, 200).unwrap(),
            "Attached image: /tmp/shot.png"
        );
        // Multi-byte UTF-8 characters near the cap never panic or exceed `max_bytes`.
        let caption = "🔥".repeat(40);
        let max_bytes = 80;
        let combined = combine_caption_and_line(&caption, marker, max_bytes).unwrap();
        assert!(combined.len() <= max_bytes, "{} > {max_bytes}", combined.len());
        assert!(combined.ends_with(&format!("\n{marker}")), "{combined}");
    }

    #[tokio::test]
    async fn streaming_caps_abort_oversized_documents_and_images_and_cap_redirects() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                let path = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or_default();
                if path.starts_with("/loop") {
                    let resp = "HTTP/1.1 302 Found\r\nlocation: /loop\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if path == "/big-pdf" {
                    // Stream > 10 MB PDF without content-length (chunked/connection-close) to prove streaming cutoff.
                    let _ = socket
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/pdf\r\nconnection: close\r\n\r\n%PDF-1.7\n")
                        .await;
                    let block = vec![b'A'; 256 * 1024];
                    for _ in 0..45 {
                        if socket.write_all(&block).await.is_err() {
                            break;
                        }
                    }
                } else if path == "/big-png" {
                    // Advertised > 20 MB image rejected immediately on Content-Length.
                    let huge = MAX_IMAGE_BYTES + 1024;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {huge}\r\nconnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                }
                let _ = socket.flush().await;
            }
        });

        assert!(matches!(
            download_bounded(&format!("{base}/loop"), &base).await,
            Err(MediaError::UnsafeUrl(_))
        ));
        assert_eq!(
            download_bounded(&format!("{base}/big-pdf"), &base).await.err(),
            Some(MediaError::Unsupported)
        );
        assert_eq!(
            download_bounded(&format!("{base}/big-png"), &base).await.err(),
            Some(MediaError::Unsupported)
        );
    }
}
