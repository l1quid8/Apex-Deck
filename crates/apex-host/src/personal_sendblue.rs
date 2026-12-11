//! Sendblue (iMessage) as a second way to talk to one assistant.
//!
//! Polling, not a webhook: `GET /api/v2/messages` is filtered to this line, so
//! nothing has to be exposed to the internet and the whole thing stops the
//! moment `privacy.local_only` goes on, the assistant is paused or archived, or
//! this machine isn't the assistant's home.
//!
//! A text arrives as `EventSource::Human` with a hashed request id, so it
//! carries exactly the authority a typed message carries on that assistant —
//! no more. What makes that safe is everything around it, not the prompt:
//! iMessage only (SMS senders can be faked), exact E.164 match on the owner's
//! number, no group threads, no tapbacks, no history replay, and a handle
//! remembered across restarts so a duplicate poll is never a second request.
//! Replies only go back for events this bridge started, so anything typed in
//! Deck stays in Deck.
//!
//! Everything here assumes the worst about a failure: a send is recorded before
//! it is attempted and never repeated, a text older than ten minutes is answered
//! with "I was offline" instead of being run late, and one lock per assistant
//! keeps a poll, a notice and a test text from writing over each other.
//!
//! Credentials stay in this machine's key store (`SENDBLUE_API_KEY_ID`,
//! `SENDBLUE_API_SECRET_KEY`) and never reach a prompt or the saved document.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::personal::{now, EventSource, Notice, PersonalAssistant};
use crate::Host;

pub const KEY_ID: &str = "SENDBLUE_API_KEY_ID";
pub const KEY_SECRET: &str = "SENDBLUE_API_SECRET_KEY";

/// Where Sendblue's API lives. `SENDBLUE_API_BASE` overrides it for a loopback
/// stand-in (tests, or a proxy on this machine); a value pointing anywhere else
/// is ignored so a stray variable can't carry the keys off this machine.
const DEFAULT_BASE: &str = "https://api.sendblue.co";
/// One poll every five seconds. Sendblue allows 100 requests per 10 seconds,
/// so this uses about 2% of that.
const POLL_MS: u64 = 5_000;
/// Handles remembered so a replayed poll is never a second request.
const MAX_SEEN: usize = 2_000;
/// Messages remembered as already texted.
const MAX_SENT: usize = 1_000;
/// `message#part` marks for sends that were attempted.
const MAX_ATTEMPTED: usize = 3_000;
/// Longest single text. iMessage holds more, but short texts arrive better.
const CHUNK: usize = 3_000;
/// Replies texted per pass, so one long backlog can't burn the rate limit.
const PER_PASS: usize = 6;
/// Texts picked up per pass. The rest wait for the next poll, in order.
const MAX_TEXTS_PER_PASS: usize = 10;
/// Messages asked for per poll. Ascending order means the oldest come first.
const PAGE: u64 = 50;
/// Nothing older than this is run at pickup. A machine that slept, or a bridge
/// that was paused or local-only, must not replay a conversation hours late.
const STALE_MS: u64 = 10 * 60_000;
/// Sendblue filters on creation time while the messages carry a send time, so
/// each poll reaches a little further back than the newest message seen.
/// `seen` makes the overlap free.
const OVERLAP_MS: u64 = 2 * 60_000;

/// How notices reach the phone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum NoticeMode {
    #[default]
    Off,
    Urgent,
}

/// The assistant's own Sendblue settings. Not secret: both numbers, whether
/// texting is on, and which notices get mirrored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Configure {
    #[serde(default)]
    pub sendblue_number: String,
    #[serde(default)]
    pub owner_number: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub notices: NoticeMode,
}

impl Configure {
    fn ready(&self) -> bool {
        e164(&self.sendblue_number).is_some() && e164(&self.owner_number).is_some()
    }
}

/// What the Connections panel shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Both phone numbers are saved.
    pub configured: bool,
    /// The user switched texting on.
    pub enabled: bool,
    /// Both keys are saved on this machine.
    pub connected: bool,
    pub sendblue_number: String,
    pub owner_number: String,
    pub notices: NoticeMode,
    /// The machine that polls this line. Only that one does.
    pub host_id: String,
    pub polling_here: bool,
    pub last_poll_at: Option<u64>,
    pub last_error: Option<String>,
    /// A sender that was dropped, so the panel can say why nothing happened.
    pub last_ignored: Option<String>,
    /// Replies one of whose parts may not have arrived. Never resent.
    pub undelivered: u32,
}

/// The outcome of a test text, so the panel can show Sendblue's own words.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReceipt {
    pub number: String,
    pub message_handle: Option<String>,
}

/// The keys for this machine's Sendblue account.
#[derive(Clone, Debug)]
pub(crate) struct Keys {
    pub id: String,
    pub secret: String,
}

impl Keys {
    /// Saved keys first, then the environment, exactly like other connectors.
    pub(crate) fn load() -> Option<Keys> {
        let id = apex_adapters::keys::lookup(KEY_ID).filter(|k| !k.trim().is_empty())?;
        let secret = apex_adapters::keys::lookup(KEY_SECRET).filter(|k| !k.trim().is_empty())?;
        Some(Keys { id, secret })
    }
}

/// Polling state, kept beside the assistant's other plain records. It grants
/// nothing: it only decides what has already been answered and sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct State {
    /// `created_at_gte` for the next poll, ISO 8601 UTC.
    #[serde(default)]
    watermark: Option<String>,
    /// Messages older than this are never texted back: no replay of history,
    /// and no backlog from a pause.
    #[serde(default)]
    started_at: u64,
    /// Message handles already answered or deliberately dropped.
    #[serde(default)]
    seen: Vec<String>,
    /// Message ids and notice keys already texted.
    #[serde(default)]
    sent: Vec<String>,
    /// Request ids this bridge made, so only its own events reply to the phone.
    #[serde(default)]
    requests: Vec<String>,
    /// `message#part`, recorded just before its one attempt.
    #[serde(default)]
    attempted: Vec<String>,
    /// Replies one of whose parts may not have arrived. Never resent.
    #[serde(default)]
    unclear: Vec<String>,
    #[serde(default)]
    last_poll_at: Option<u64>,
    #[serde(default)]
    last_error: Option<String>,
    /// The sender that was dropped last, in the panel's words.
    #[serde(default)]
    last_ignored: Option<String>,
    /// The last "I was offline" reply, so a backlog doesn't repeat it.
    #[serde(default)]
    offline_at: u64,
    /// No poll before this, after a rate limit or an error.
    #[serde(default)]
    retry_at: u64,
    /// Consecutive failures, for the backoff curve.
    #[serde(default)]
    misses: u32,
}

fn push_bounded(list: &mut Vec<String>, value: String, cap: usize) {
    if list.iter().any(|item| item == &value) {
        return;
    }
    list.push(value);
    if list.len() > cap {
        let extra = list.len() - cap;
        list.drain(..extra);
    }
}

/// When the worker loop should next look for texts. Cheap enough to read on
/// every turn of that loop without touching the saved document.
#[derive(Default)]
pub(crate) struct Schedule {
    next_poll: AtomicU64,
    running: AtomicBool,
}

/// Held for the length of one pass. A panic in the pass releases the flag on
/// the way out, so one bad poll can't stop every poll after it.
struct Running<'a>(&'a Schedule);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

impl Schedule {
    pub(crate) fn due(&self, at: u64) -> bool {
        at >= self.next_poll.load(Ordering::SeqCst)
    }
    /// Poll now: settings changed.
    fn wake(&self, at: u64) {
        self.next_poll.store(at, Ordering::SeqCst);
    }
    /// When the next pass is due.
    pub(crate) fn wait(&self, at: u64) -> u64 {
        self.next_poll.load(Ordering::SeqCst).saturating_sub(at)
    }
    /// Claimed by the worker loop so it can keep waiting inside that time.
    pub(crate) fn defer(&self, at: u64) {
        self.next_poll.store(at, Ordering::SeqCst);
    }
    /// True if this caller is now the only pass running.
    fn begin(&self) -> bool {
        !self.running.swap(true, Ordering::SeqCst)
    }
    fn end(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

fn base() -> String {
    let Ok(raw) = std::env::var("SENDBLUE_API_BASE") else { return DEFAULT_BASE.to_owned() };
    let raw = raw.trim().trim_end_matches('/');
    if loopback(raw) { raw.to_owned() } else { DEFAULT_BASE.to_owned() }
}

/// Is this a stand-in on this machine? Anything else is ignored.
fn loopback(url: &str) -> bool {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")).unwrap_or_default();
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// `+15551234567`, with no spaces, dashes or brackets. Anything else — an
/// Apple ID email, a short code, a number without a country code — is refused.
pub(crate) fn e164(value: &str) -> Option<String> {
    let digits: String = value.trim().chars().filter(|c| *c != ' ' && *c != '-' && *c != '(' && *c != ')' && *c != '.').collect();
    let body = digits.strip_prefix('+')?;
    let count = body.chars().count();
    if !(8..=15).contains(&count) || !body.chars().all(|c| c.is_ascii_digit()) || body.starts_with('0') {
        return None;
    }
    Some(digits)
}

fn iso(at_ms: u64) -> String {
    jiff::Timestamp::from_millisecond(at_ms as i64).map(|t| t.to_string())
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

fn millis(iso: &str) -> Option<u64> {
    iso.parse::<jiff::Timestamp>().ok().and_then(|t| u64::try_from(t.as_millisecond()).ok())
}

/// The request id a text becomes. Alfred allows 128 bytes of letters, digits,
/// `-`, `_` and `:`, and a message handle may be none of those, so the handle
/// is hashed: always short, always plain, always the same for one handle.
pub(crate) fn request_for(handle: &str) -> String {
    let digest = Sha256::digest(handle.as_bytes());
    let hex: String = digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect();
    format!("sendblue:{hex}")
}

/// Sendblue's own tapbacks arrive as words and a quote — `Loved "delete the old
/// builds"` — and read like a command, so they are dropped before they can be
/// taken for one. The documented reaction fields are checked first; this is
/// the fallback for the ones Sendblue only half-labels.
pub(crate) fn tapback(text: &str) -> bool {
    let text = text.trim();
    ["Liked", "Loved", "Disliked", "Laughed at", "Emphasized", "Questioned"].iter().any(|verb| {
        text.strip_prefix(verb).is_some_and(|rest| {
            let rest = rest.trim_start();
            rest.starts_with('"') || rest.starts_with('\u{201c}') || rest.starts_with('\u{201d}') || rest.starts_with('\u{300c}')
        })
    })
}

/// What one inbound message turns into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Inbound {
    Text(String),
    /// A picture or location with no words. Answering it is a waste of a text.
    Media,
    /// Not the owner, not iMessage, a group, a tapback or an empty line.
    Drop,
}

/// Fail closed: every check must pass, and anything unrecognised is dropped.
/// The query no longer asks Sendblue to filter the sender or the service, so
/// this is the one place that decides.
pub(crate) fn classify(message: &Value, owner: &str) -> Inbound {
    let text_field = |name: &str| message.get(name).and_then(Value::as_str);
    let flag = |name: &str| message.get(name).and_then(Value::as_bool);
    // iMessage only. SMS sender ids can be faked, RCS is looser still, and
    // `was_downgraded` means Sendblue already fell back to plain SMS.
    if text_field("service") != Some("iMessage") || flag("was_downgraded") == Some(true) {
        return Inbound::Drop;
    }
    if flag("is_outbound") != Some(false) {
        return Inbound::Drop;
    }
    if text_field("group_id").is_some_and(|group| !group.trim().is_empty()) || text_field("message_type") == Some("group") {
        return Inbound::Drop;
    }
    // A tapback is not a message: it would answer "loved it" with an essay.
    if flag("is_reaction") == Some(true) || text_field("reaction_type").is_some() || text_field("reaction_target_message_handle").is_some() {
        return Inbound::Drop;
    }
    match text_field("from_number").and_then(e164) {
        Some(from) if from == owner => {}
        _ => return Inbound::Drop,
    }
    let text = text_field("content").unwrap_or_default().trim();
    if text.is_empty() {
        let media = message.get("media_url").is_some() || message.get("location").is_some() || text_field("message_type") == Some("location");
        return if media { Inbound::Media } else { Inbound::Drop };
    }
    if tapback(text) {
        return Inbound::Drop;
    }
    Inbound::Text(text.to_owned())
}

/// A dropped sender, in the panel's words, so a text from an Apple ID email
/// doesn't just vanish.
pub(crate) fn ignored_note(message: &Value, owner: &str) -> Option<String> {
    let from = message.get("from_number").and_then(Value::as_str)?.trim();
    if from.is_empty() || e164(from).as_deref() == Some(owner) {
        return None;
    }
    Some(if from.contains('@') {
        format!("Ignored a message from {from}: that is an Apple ID email, not your number. Start the chat from your phone number.")
    } else {
        format!("Ignored a message from {from}: only your own number is answered.")
    })
}

/// One failed poll, in the words the panel should show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fetch {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub error: String,
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("apex-deck-assistant")
        .build()
        .map_err(|error| format!("Could not start the Sendblue connection: {error}"))
}

/// Sendblue's own complaint, when it sends one. A declined send comes back as
/// HTTP 400 with `status: "DECLINED"` and `error_reason` or `error_key`, so
/// those are read too.
fn complaint(status: u16, body: &Value) -> String {
    for path in [
        &["error_reason"][..],
        &["error_message"][..],
        &["error_key"][..],
        &["message"][..],
        &["error_detail"][..],
        &["error", "message"][..],
        &["data", "error_reason"][..],
        &["data", "error_message"][..],
    ] {
        let mut cursor = body;
        let mut found = true;
        for key in path {
            match cursor.get(key) {
                Some(next) => cursor = next,
                None => {
                    found = false;
                    break;
                }
            }
        }
        if let (true, Some(text)) = (found, cursor.as_str()) {
            if !text.trim().is_empty() {
                return text.trim().to_owned();
            }
        }
    }
    match status {
        401 | 403 => "Sendblue refused the key. Check the API key ID and secret in Connections.".to_owned(),
        404 => "Sendblue didn't recognise that line. Check the Sendblue number.".to_owned(),
        429 => "Sendblue asked me to slow down.".to_owned(),
        400 => "Sendblue declined that message.".to_owned(),
        _ => format!("Sendblue answered {status}."),
    }
}

/// `DECLINED` is a refusal even when it arrives with a 2xx.
fn declined(body: &Value) -> bool {
    body.get("status").and_then(Value::as_str).is_some_and(|status| {
        status.eq_ignore_ascii_case("ERROR") || status.eq_ignore_ascii_case("DECLINED")
    })
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers.get(reqwest::header::RETRY_AFTER).and_then(|value| value.to_str().ok()).and_then(|value| value.trim().parse::<u64>().ok())
}

/// Inbound texts since `watermark`, oldest first. A rate limit comes back as
/// status 429 with the delay Sendblue asked for. No `offset` paging: ascending
/// order plus the watermark walks the list a page at a time without repeating.
pub(crate) async fn list_inbound(base: &str, keys: &Keys, cfg: &Configure, watermark: &str) -> Result<Vec<Value>, Fetch> {
    let client = client().map_err(|error| Fetch { status: 0, retry_after: None, error })?;
    let response = client
        .get(format!("{base}/api/v2/messages"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .query(&[
            ("is_outbound", "false"),
            ("sendblue_number", cfg.sendblue_number.as_str()),
            ("created_at_gte", watermark),
            ("order_by", "createdAt"),
            ("order_direction", "asc"),
            ("limit", &PAGE.to_string()),
        ])
        .send()
        .await
        .map_err(|error| Fetch { status: 0, retry_after: None, error: format!("Could not reach Sendblue: {error}") })?;
    let status = response.status().as_u16();
    let wait = retry_after(response.headers());
    let raw = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
    if status >= 300 || declined(&body) {
        return Err(Fetch { status, retry_after: wait, error: complaint(status, &body) });
    }
    // No list at all is a failure, not an empty inbox: an answer we can't read
    // must not look like "nothing to do".
    let Some(data) = body.get("data").and_then(Value::as_array) else {
        return Err(Fetch { status, retry_after: wait, error: "Sendblue's answer had no message list.".into() });
    };
    Ok(data.clone())
}

/// One plain text. `Idempotency-Key` is derived from what is being sent. The
/// docs list the header but don't promise what it does, so the state file is
/// what actually stops a repeat; this is a second belt.
pub(crate) async fn send_text(base: &str, keys: &Keys, cfg: &Configure, number: &str, content: &str, idempotency: &str) -> Result<Option<String>, String> {
    let response = client()?
        .post(format!("{base}/api/send-message"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .header("Idempotency-Key", idempotency)
        .json(&json!({ "number": number, "content": content, "from_number": cfg.sendblue_number }))
        .send()
        .await
        .map_err(|error| format!("Could not reach Sendblue: {error}"))?;
    let status = response.status().as_u16();
    let raw = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
    if status >= 300 || declined(&body) {
        return Err(complaint(status, &body));
    }
    let handle = body.get("message_handle").and_then(Value::as_str)
        .or_else(|| body.get("data").and_then(|data| data.get("message_handle")).and_then(Value::as_str))
        .map(str::to_owned);
    Ok(handle)
}

/// Markdown flattened into what iMessage actually shows: no asterisks, no
/// backticks, no `#`, and a link's address kept in brackets where it can be read.
pub(crate) fn plain_text(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        let kept = if trimmed.starts_with('#') {
            trimmed.trim_start_matches('#').trim_start()
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let indent = &line[..line.len() - trimmed.len()];
            out.push_str(indent);
            out.push_str("• ");
            rest
        } else {
            line
        };
        out.push_str(kept);
        out.push('\n');
    }
    let chars: Vec<char> = out.chars().collect();
    let mut flat = String::with_capacity(out.len());
    let mut index = 0;
    let mut code = false;
    while index < chars.len() {
        match chars[index] {
            '`' => {
                code = !code;
                index += 1;
            }
            '*' if !code => index += 1,
            '_' if !code => {
                // Emphasis markers vanish; underscores inside a word stay.
                let before = index.checked_sub(1).and_then(|i| chars.get(i)).is_some_and(|c| c.is_alphanumeric());
                let after = chars.get(index + 1).is_some_and(|c| c.is_alphanumeric());
                if before && after {
                    flat.push('_');
                }
                index += 1;
            }
            '[' if !code => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end + 1 < chars.len() && chars[end + 1] == '(' {
                    let mut close = end + 2;
                    while close < chars.len() && chars[close] != ')' {
                        close += 1;
                    }
                    if close < chars.len() {
                        let label: String = chars[index + 1..end].iter().collect();
                        let url: String = chars[end + 2..close].iter().collect();
                        if label.trim() == url.trim() {
                            flat.push_str(&url);
                        } else {
                            flat.push_str(&format!("{label} ({url})"));
                        }
                        index = close + 1;
                        continue;
                    }
                }
                flat.push('[');
                index += 1;
            }
            c => {
                flat.push(c);
                index += 1;
            }
        }
    }
    // A quote's marker is gone; keep the blank lines between paragraphs.
    let mut collapsed = String::with_capacity(flat.len());
    let mut blanks = 0;
    for line in flat.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            blanks += 1;
            continue;
        }
        if !collapsed.is_empty() {
            collapsed.push('\n');
            if blanks > 0 {
                collapsed.push('\n');
            }
        }
        blanks = 0;
        collapsed.push_str(line);
    }
    collapsed.trim().to_owned()
}

/// Split a long answer into texts that arrive whole. The parts keep their
/// order, and each part is remembered on its own, so a retry repeats nothing.
pub(crate) fn chunks(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    if rest.is_empty() {
        return parts;
    }
    while rest.chars().count() > CHUNK {
        // The byte just past the CHUNK-th character.
        let cut = rest.char_indices().nth(CHUNK).map(|(at, _)| at).unwrap_or(rest.len());
        // Prefer a paragraph, then a line, then a sentence boundary.
        let head = &rest[..cut];
        let at = head.rfind("\n\n").or_else(|| head.rfind('\n')).or_else(|| head.rfind(". ")).map(|at| at + 1)
            .filter(|at| *at > CHUNK / 3)
            .unwrap_or(cut);
        parts.push(rest[..at].trim().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest.to_owned());
    }
    parts
}

/// Events whose answer belongs on the phone: the ones this bridge started, plus
/// the follow-ups (`report:` and `consolidate:`) that finish them. A request id
/// counts only when this bridge made it, so a Deck-typed id that happens to
/// start with `sendblue:` is never texted.
pub(crate) fn tracked(assistant: &PersonalAssistant, state: &State) -> HashSet<String> {
    let mut tracked: HashSet<String> = assistant
        .events
        .iter()
        .filter(|event| state.requests.iter().any(|request| request == &event.request_id))
        .map(|event| event.id.clone())
        .collect();
    let mut grew = true;
    while grew {
        grew = false;
        for event in &assistant.events {
            if tracked.contains(&event.id) {
                continue;
            }
            let EventSource::Internal { what } = &event.source else { continue };
            let parent = what
                .strip_prefix("consolidate:")
                .or_else(|| what.strip_prefix("report:").and_then(|id| task_parent(assistant, id)))
                .or_else(|| what.strip_prefix("delegated-report:").and_then(|id| task_parent(assistant, id)));
            if parent.is_some_and(|parent| tracked.contains(parent)) {
                tracked.insert(event.id.clone());
                grew = true;
            }
        }
    }
    tracked
}

fn task_parent<'a>(assistant: &'a PersonalAssistant, task_id: &str) -> Option<&'a str> {
    assistant.tasks.iter().find(|task| task.id == task_id).map(|task| task.from_event.as_str())
}

/// One thing to text back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Outgoing {
    /// The message id, which is what the state remembers.
    pub id: String,
    pub text: String,
}

/// What the phone should hear next: answers to its own questions, and a note
/// when one of them stopped at an approval. Nothing older than the moment the
/// bridge was switched on, and nothing already texted or given up on.
pub(crate) fn pending(assistant: &PersonalAssistant, tracked: &HashSet<String>, state: &State) -> Vec<Outgoing> {
    let mut out = Vec::new();
    for message in &assistant.messages {
        if out.len() >= PER_PASS * 2 {
            break;
        }
        if message.at < state.started_at || message.text.trim().is_empty() {
            continue;
        }
        let Some(event) = message.event_id.as_deref() else { continue };
        if !tracked.contains(event) {
            continue;
        }
        if state.sent.iter().chain(state.unclear.iter()).any(|done| done == &message.id) {
            continue;
        }
        let text = match (message.role.as_str(), message.kind.as_str()) {
            ("assistant", _) => message.text.clone(),
            // Work a text started that stopped at an approval: say so on the
            // phone whatever the notice setting, or the phone just goes quiet.
            ("system", "approval") => format!("Waiting for your OK in Deck: {}", message.text),
            _ => continue,
        };
        out.push(Outgoing { id: message.id.clone(), text });
    }
    out
}

fn safe_name(id: &str) -> String {
    let cleaned: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if cleaned.is_empty() { "assistant".to_owned() } else { cleaned }
}

/// Read one assistant's polling state. A damaged file starts over rather than
/// wedging the bridge.
fn read_state(path: &PathBuf) -> State {
    crate::plain_file::read::<State>(path).ok().flatten().unwrap_or_default()
}

fn write_state(path: &PathBuf, state: &State) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("Could not save the Sendblue state: {error}"))?;
    }
    crate::plain_file::save(path, state)
}

impl Host {
    fn sendblue_path(&self, assistant_id: &str) -> PathBuf {
        self.data_dir().join("sendblue").join(format!("{}.json", safe_name(assistant_id)))
    }

    /// One lock per assistant, around every read-modify-write of that
    /// assistant's state file. Without it a test text or a notice can save a
    /// copy read before a poll, and `sent` goes back in time.
    pub(crate) fn sendblue_lock(&self, assistant_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.sendblue_locks.lock().unwrap_or_else(|error| error.into_inner());
        locks.entry(safe_name(assistant_id)).or_default().clone()
    }

    fn sendblue_status_of(&self, assistant: &PersonalAssistant, local: Option<&str>) -> Status {
        let cfg = Configure::load(assistant);
        let state = read_state(&self.sendblue_path(&assistant.id));
        let host_id = assistant.host_id.clone();
        Status {
            configured: cfg.ready(),
            enabled: cfg.enabled,
            connected: Keys::load().is_some(),
            sendblue_number: cfg.sendblue_number.clone(),
            owner_number: cfg.owner_number.clone(),
            notices: cfg.notices,
            polling_here: local.is_some_and(|local| local == host_id),
            host_id,
            last_poll_at: state.last_poll_at,
            last_error: state.last_error,
            last_ignored: state.last_ignored,
            undelivered: u32::try_from(state.unclear.len()).unwrap_or(u32::MAX),
        }
    }

    pub fn personal_sendblue_status(&self, assistant_id: &str) -> Result<Status, String> {
        let assistant = self.personal_get(assistant_id)?;
        let local = self.local_host_id().ok();
        Ok(self.sendblue_status_of(&assistant, local.as_deref()))
    }

    /// Save the numbers and switches. Turning texting on — or changing either
    /// number — starts the poll from now, so old texts are answered with "I was
    /// offline" rather than run. A notices change is not a restart: nothing is
    /// texted twice. Either way the next pass is due immediately and a backoff
    /// left over from a bad key is cleared.
    pub async fn personal_sendblue_configure(&self, assistant_id: &str, input: Configure) -> Result<Status, String> {
        let sendblue_number = e164(&input.sendblue_number)
            .ok_or("The Sendblue number must be an E.164 phone number, like +15551234567.")?;
        let owner_number = e164(&input.owner_number).ok_or("Your number must be an E.164 phone number, like +15551234567.")?;
        if input.enabled && sendblue_number == owner_number {
            return Err("The Sendblue line and your own number have to be different.".into());
        }
        // One owner per line: two assistants on one number would both answer.
        for other in self.personal_list()? {
            if other.id == assistant_id || other.archived_at.is_some() {
                continue;
            }
            let theirs = Configure::load(&other);
            if theirs.enabled && theirs.ready() && theirs.sendblue_number == sendblue_number {
                return Err(format!("{} already answers texts on {sendblue_number}. Use a different Sendblue line here.", other.name));
            }
        }
        let cfg = Configure { sendblue_number, owner_number, enabled: input.enabled, notices: input.notices };
        let previous = Configure::load(&self.personal_get(assistant_id)?);
        let restart = !previous.enabled
            || previous.sendblue_number != cfg.sendblue_number
            || previous.owner_number != cfg.owner_number;
        let lock = self.sendblue_lock(assistant_id);
        let _guard = lock.lock().await;
        self.change_assistant(assistant_id, |assistant| assistant.save_sendblue(&cfg))?;
        let path = self.sendblue_path(assistant_id);
        let mut state = read_state(&path);
        state.retry_at = 0;
        state.misses = 0;
        if restart {
            state.watermark = if cfg.enabled { Some(iso(now())) } else { None };
            state.started_at = now();
        }
        write_state(&path, &state)?;
        self.sendblue.wake(0);
        self.personal_sendblue_status(assistant_id)
    }

    /// Forget the numbers and everything remembered about the line. The keys
    /// stay until the panel removes them.
    pub async fn personal_sendblue_disconnect(&self, assistant_id: &str) -> Result<Status, String> {
        let lock = self.sendblue_lock(assistant_id);
        let _guard = lock.lock().await;
        self.change_assistant(assistant_id, |assistant| assistant.save_sendblue(&Configure::default()).map(|_| ()))?;
        let path = self.sendblue_path(assistant_id);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Could not clear the Sendblue state: {error}")),
        }
        self.personal_sendblue_status(assistant_id)
    }

    /// Text the owner once, so a bad key or a number that was never opted in
    /// shows up here instead of in a log.
    pub async fn personal_sendblue_test(self: &Arc<Self>, assistant_id: &str) -> Result<TestReceipt, String> {
        let assistant = self.personal_get(assistant_id)?;
        if let Some(why) = self.sendblue_paused(&assistant) {
            return Err(format!("{why} A test text would have to leave this machine, so it isn't sent."));
        }
        let cfg = Configure::load(&assistant);
        if !cfg.ready() {
            return Err("Save both phone numbers in Connections first.".into());
        }
        let keys = Keys::load().ok_or("Save the Sendblue API key ID and secret key first.")?;
        let lock = self.sendblue_lock(assistant_id);
        let _guard = lock.lock().await;
        let at = now();
        let text = format!("{} here. Your iMessage bridge is connected.", assistant.name);
        let handle = send_text(&base(), &keys, &cfg, &cfg.owner_number, &text, &format!("apex-test-{assistant_id}-{at}")).await
            .map_err(|error| format!("Sendblue didn't take the test text: {error}"))?;
        let path = self.sendblue_path(assistant_id);
        let mut state = read_state(&path);
        state.last_error = None;
        write_state(&path, &state)?;
        Ok(TestReceipt { number: cfg.owner_number, message_handle: handle })
    }

    /// One pass over every assistant with texting on. Called by the worker
    /// loop; harmless to call by hand in a test.
    pub async fn personal_sendblue_pass(self: &Arc<Self>) {
        if !self.sendblue.begin() {
            return;
        }
        // Released on the way out, panic or not: a stuck flag would stop every
        // poll after one bad pass.
        let _running = Running(&self.sendblue);
        let at = now();
        let assistants = match self.personal_list() {
            Ok(assistants) => assistants,
            Err(error) => {
                eprintln!("Sendblue: {error}");
                self.sendblue.defer(at + POLL_MS);
                return;
            }
        };
        let mut enabled = 0;
        for assistant in assistants {
            let cfg = Configure::load(&assistant);
            if !cfg.enabled {
                continue;
            }
            enabled += 1;
            let path = self.sendblue_path(&assistant.id);
            // A line that asked for a pause is left alone until it expires.
            if read_state(&path).retry_at > at {
                continue;
            }
            if let Err(error) = self.sendblue_poll(&assistant, &cfg, &path).await {
                eprintln!("Sendblue: {error}");
            }
            if let Err(error) = self.sendblue_deliver(&assistant, &path).await {
                eprintln!("Sendblue: {error}");
            }
        }
        // Nothing switched on: one look a minute is enough to notice a change.
        self.sendblue.defer(if enabled == 0 { at + 60_000 } else { at + POLL_MS });
    }

    /// Why this machine won't poll right now, if it won't.
    fn sendblue_paused(&self, assistant: &PersonalAssistant) -> Option<String> {
        if assistant.archived_at.is_some() {
            return Some("This assistant is archived.".into());
        }
        if assistant.paused {
            return Some("This assistant is paused.".into());
        }
        if assistant.privacy.local_only {
            return Some("Local-only mode is on, so nothing that uses the network runs.".into());
        }
        match self.local_host_id() {
            Ok(local) if local == assistant.host_id => None,
            Ok(_) => Some("This assistant lives on another machine, so that machine answers its texts.".into()),
            Err(error) => Some(error),
        }
    }

    async fn sendblue_poll(&self, assistant: &PersonalAssistant, cfg: &Configure, path: &PathBuf) -> Result<(), String> {
        let lock = self.sendblue_lock(&assistant.id);
        let _guard = lock.lock().await;
        let mut state = read_state(path);
        if let Some(why) = self.sendblue_paused(assistant) {
            // The watermark stays where it was: whatever arrives while we are
            // away is judged by its age when the bridge is back, not run.
            state.last_error = Some(why);
            return write_state(path, &state);
        }
        let Some(keys) = Keys::load() else {
            state.last_error = Some("Save the Sendblue API key ID and secret key in Connections.".into());
            return write_state(path, &state);
        };
        if !cfg.ready() {
            state.last_error = Some("Save both phone numbers in Connections.".into());
            return write_state(path, &state);
        }
        // First poll starts from now: history is never answered.
        let Some(watermark) = state.watermark.clone() else {
            state.watermark = Some(iso(now()));
            state.last_poll_at = Some(now());
            state.last_error = None;
            return write_state(path, &state);
        };
        let messages = match list_inbound(&base(), &keys, cfg, &watermark).await {
            Ok(messages) => messages,
            Err(fetch) => {
                state.misses = state.misses.saturating_add(1);
                let wait = fetch.retry_after.map(|seconds| seconds.min(600) * 1_000).unwrap_or_else(|| {
                    // 5s, 10s, 20s … up to five minutes.
                    (POLL_MS << state.misses.min(6)).min(300_000)
                });
                state.retry_at = now() + wait;
                state.last_error = Some(match fetch.status {
                    429 => format!("{} I'll slow down and try again.", fetch.error),
                    _ => fetch.error,
                });
                write_state(path, &state)?;
                return Ok(());
            }
        };
        // Reaching Sendblue clears an old complaint; a fresh one replaces it.
        state.last_error = None;
        let owner = cfg.owner_number.clone();
        let watermark_ms = millis(&watermark).unwrap_or_else(now);
        let mut latest = watermark_ms;
        let mut stale = false;
        let mut media = false;
        let mut taken = 0;
        let mut refusal: Option<String> = None;
        for message in messages {
            let handle = message.get("message_handle").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            let sent_at = message.get("date_sent").and_then(Value::as_str).and_then(millis)
                .or_else(|| message.get("date_created").and_then(Value::as_str).and_then(millis))
                .unwrap_or_else(now);
            if sent_at > latest {
                latest = sent_at;
            }
            if handle.is_empty() || state.seen.iter().any(|seen| seen == &handle) {
                continue;
            }
            match classify(&message, &owner) {
                Inbound::Drop => {
                    if let Some(note) = ignored_note(&message, &owner) {
                        state.last_ignored = Some(note);
                    }
                }
                Inbound::Media => {
                    if taken < MAX_TEXTS_PER_PASS {
                        media = true;
                        taken += 1;
                        push_bounded(&mut state.seen, handle, MAX_SEEN);
                        continue;
                    }
                }
                Inbound::Text(text) => {
                    if taken < MAX_TEXTS_PER_PASS {
                        taken += 1;
                        if sent_at.saturating_add(STALE_MS) < now() {
                            // Asleep, paused or local-only when it arrived: running
                            // it late at full access is worse than a short apology.
                            stale = true;
                        } else {
                            let request = request_for(&handle);
                            match self.personal_send_with_context(&assistant.id, &request, &text, None) {
                                Ok(_) => {
                                    push_bounded(&mut state.requests, request, MAX_SEEN);
                                    self.personal_wake.notify_one();
                                }
                                Err(error) => {
                                    refusal = Some(error);
                                    push_bounded(&mut state.seen, handle, MAX_SEEN);
                                    break;
                                }
                            }
                        }
                        push_bounded(&mut state.seen, handle, MAX_SEEN);
                        continue;
                    }
                }
            }
            // Left for the next pass, in order, rather than dropped.
            if taken >= MAX_TEXTS_PER_PASS {
                break;
            }
            push_bounded(&mut state.seen, handle, MAX_SEEN);
        }
        if latest > watermark_ms {
            // A little further back than the newest message: Sendblue filters on
            // creation time, and `seen` makes the overlap cost nothing.
            state.watermark = Some(iso(latest.saturating_sub(OVERLAP_MS)));
        }
        state.last_poll_at = Some(now());
        state.misses = 0;
        state.retry_at = 0;
        write_state(path, &state)?;
        if stale && now().saturating_sub(state.offline_at) > STALE_MS {
            state.offline_at = now();
            let _ = send_text(&base(), &keys, cfg, &owner, "I was offline, resend if you still want this.", &format!("apex-{}-offline-{}", safe_name(&assistant.id), state.offline_at)).await;
            write_state(path, &state)?;
        }
        if media {
            let _ = send_text(&base(), &keys, cfg, &owner, "Text only for now.", &format!("apex-{}-media-{}", safe_name(&assistant.id), now())).await;
        }
        if let Some(error) = refusal {
            // Never mark a refused text seen and say nothing: the phone would
            // just go quiet.
            let _ = send_text(&base(), &keys, cfg, &owner, &format!("I couldn't take that: {error}"), &format!("apex-{}-refused-{}", safe_name(&assistant.id), now())).await;
            state.last_error = Some(error);
            write_state(path, &state)?;
        }
        Ok(())
    }

    /// Text the answers whose questions came from the phone. Deck-typed
    /// messages never come through here, because only this bridge's requests
    /// are tracked. Each part is recorded before its one attempt and is never
    /// repeated: a reply that may not have arrived is reported, not resent.
    async fn sendblue_deliver(self: &Arc<Self>, assistant: &PersonalAssistant, path: &PathBuf) -> Result<(), String> {
        let assistant = self.personal_get(&assistant.id)?;
        let cfg = Configure::load(&assistant);
        if !cfg.enabled || !cfg.ready() || self.sendblue_paused(&assistant).is_some() {
            return Ok(());
        }
        let Some(keys) = Keys::load() else { return Ok(()) };
        let lock = self.sendblue_lock(&assistant.id);
        let _guard = lock.lock().await;
        let mut state = read_state(path);
        let tracked = tracked(&assistant, &state);
        if tracked.is_empty() {
            return Ok(());
        }
        let mut remaining = PER_PASS;
        for outgoing in pending(&assistant, &tracked, &state) {
            if remaining == 0 {
                break;
            }
            let text = plain_text(&outgoing.text);
            if text.is_empty() {
                push_bounded(&mut state.sent, outgoing.id, MAX_SENT);
                write_state(path, &state)?;
                continue;
            }
            remaining = remaining.saturating_sub(1);
            let mut failed = false;
            for (index, part) in chunks(&text).into_iter().enumerate() {
                let token = format!("{}#{index}", outgoing.id);
                if state.attempted.iter().any(|tried| tried == &token) {
                    continue;
                }
                // Recorded before the call: a crash or a timeout must not send
                // the same words twice.
                push_bounded(&mut state.attempted, token, MAX_ATTEMPTED);
                write_state(path, &state)?;
                let key = format!("apex-{}-{}-{index}", safe_name(&assistant.id), safe_name(&outgoing.id));
                if let Err(error) = send_text(&base(), &keys, &cfg, &cfg.owner_number, &part, &key).await {
                    push_bounded(&mut state.unclear, outgoing.id.clone(), MAX_SENT);
                    state.last_error = Some(format!("{error} That reply may not have arrived."));
                    failed = true;
                    break;
                }
            }
            if failed {
                write_state(path, &state)?;
                return Ok(());
            }
            push_bounded(&mut state.sent, outgoing.id, MAX_SENT);
            write_state(path, &state)?;
        }
        Ok(())
    }

    /// Mirror the notices the phone would have pushed, when the assistant asked
    /// for that. Urgent only: everything else stays in Deck, and quiet hours
    /// and digests already held these back before they got here.
    pub async fn personal_sendblue_notices(self: &Arc<Self>, notices: Vec<(String, Notice)>) {
        let urgent: Vec<(String, Notice)> = notices.into_iter().filter(|(_, notice)| notice.urgent).collect();
        if urgent.is_empty() {
            return;
        }
        let Some(keys) = Keys::load() else { return };
        for (assistant_id, notice) in urgent {
            let Ok(assistant) = self.personal_get(&assistant_id) else { continue };
            let cfg = Configure::load(&assistant);
            if !cfg.enabled || cfg.notices != NoticeMode::Urgent || !cfg.ready() {
                continue;
            }
            if self.sendblue_paused(&assistant).is_some() {
                continue;
            }
            let path = self.sendblue_path(&assistant.id);
            let lock = self.sendblue_lock(&assistant.id);
            let _guard = lock.lock().await;
            let mut state = read_state(&path);
            let key = format!("notice-{}", notice.id);
            if state.sent.iter().any(|sent| sent == &key) {
                continue;
            }
            let text = plain_text(&notice.text);
            if text.is_empty() {
                continue;
            }
            if send_text(&base(), &keys, &cfg, &cfg.owner_number, &text, &format!("apex-{}-{}", safe_name(&assistant.id), safe_name(&key))).await.is_ok() {
                push_bounded(&mut state.sent, key, MAX_SENT);
                let _ = write_state(&path, &state);
            }
        }
    }
}

impl PersonalAssistant {
    /// The Sendblue settings saved with this assistant. Not secret, so it lives
    /// in the document beside the other switches.
    pub fn sendblue(&self) -> Configure {
        self.extra.get("sendblue").and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default()
    }

    fn save_sendblue(&mut self, cfg: &Configure) -> Result<(), String> {
        let value = serde_json::to_value(cfg).map_err(|error| error.to_string())?;
        if value.get("enabled").and_then(Value::as_bool) == Some(false) && value.get("notices").and_then(Value::as_str) == Some("off") && !cfg.ready() {
            self.extra.remove("sendblue");
        } else {
            self.extra.insert("sendblue".into(), value);
        }
        Ok(())
    }
}

impl Configure {
    pub(crate) fn load(assistant: &PersonalAssistant) -> Configure {
        assistant.sendblue()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::PersonalMessage;

    fn message(extra: Value) -> Value {
        let mut base = json!({
            "is_outbound": false, "service": "iMessage", "group_id": null,
            "from_number": "+15559876543", "message_handle": "msg-1", "content": "Hello",
            "date_sent": "2026-01-01T00:00:00Z",
        });
        for (key, value) in extra.as_object().cloned().unwrap_or_default() {
            base[key] = value;
        }
        base
    }

    const OWNER: &str = "+15559876543";

    #[test]
    fn numbers_must_be_e164() {
        assert_eq!(e164("+1 (555) 987-6543").as_deref(), Some(OWNER));
        assert_eq!(e164("+15559876543").as_deref(), Some(OWNER));
        assert!(e164("555-987-6543").is_none());
        assert!(e164("+0155598765").is_none());
        assert!(e164("tyler@example.com").is_none());
        assert!(e164("+1234567").is_none());
    }

    #[test]
    fn only_an_imessage_from_the_owner_counts() {
        assert_eq!(classify(&message(json!({})), OWNER), Inbound::Text("Hello".into()));
        // SMS and RCS sender ids can be faked, and a downgrade means plain SMS.
        assert_eq!(classify(&message(json!({"service": "SMS"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"service": "sms"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"service": "RCS"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"service": null})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"was_downgraded": true})), OWNER), Inbound::Drop);
        // Somebody else's number, and an Apple ID email in its place.
        assert_eq!(classify(&message(json!({"from_number": "+15550000000"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"from_number": "tyler@example.com"})), OWNER), Inbound::Drop);
        // Groups, tapbacks, and our own outbound echoes.
        assert_eq!(classify(&message(json!({"group_id": "group:123"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"message_type": "group"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"is_reaction": true, "reaction_type": "love"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"is_outbound": true})), OWNER), Inbound::Drop);
        // A picture with no words is acknowledged once, not answered.
        assert_eq!(classify(&message(json!({"content": "", "media_url": "https://cdn/x.jpg"})), OWNER), Inbound::Media);
        assert_eq!(classify(&message(json!({"content": "   "})), OWNER), Inbound::Drop);
    }

    #[test]
    fn a_tapback_is_never_read_as_a_command() {
        // Sendblue only flags reactions it identified, so the words arrive too.
        for tap in [
            "Loved \u{201c}delete the old builds\u{201d}",
            "Liked \"delete the old builds\"",
            "Disliked \"ship it\"",
            "Laughed at \u{201c}rm -rf /tmp/x\u{201d}",
            "Emphasized \"deploy\"",
            "Questioned \"drop the table\"",
        ] {
            assert_eq!(classify(&message(json!({ "content": tap })), OWNER), Inbound::Drop, "{tap}");
        }
        // Ordinary sentences still count.
        for words in ["Loved it, do it again", "Liked this a lot", "delete the old builds"] {
            assert!(matches!(classify(&message(json!({ "content": words })), OWNER), Inbound::Text(_)), "{words}");
        }
    }

    #[test]
    fn a_dropped_sender_is_named_for_the_panel() {
        let note = ignored_note(&message(json!({ "from_number": "tyler@example.com" })), OWNER).expect("a note");
        assert!(note.contains("tyler@example.com") && note.contains("Apple ID"), "{note}");
        let note = ignored_note(&message(json!({ "from_number": "+15550000000" })), OWNER).expect("a note");
        assert!(note.contains("+15550000000"), "{note}");
        // The owner, an outbound echo and a missing sender say nothing.
        assert!(ignored_note(&message(json!({})), OWNER).is_none());
        assert!(ignored_note(&message(json!({ "from_number": null })), OWNER).is_none());
    }

    #[test]
    fn request_ids_are_short_and_plain_for_any_handle() {
        for handle in ["msg-1", "a handle with spaces and 🎉", &"x".repeat(400), "grp:1\x00"] {
            let request = request_for(handle);
            assert!(request.starts_with("sendblue:"), "{request}");
            assert!(request.len() <= 128, "{} bytes", request.len());
            assert!(request.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b':'), "{request}");
            assert_eq!(request, request_for(handle), "stable for one handle");
        }
        assert_ne!(request_for("msg-1"), request_for("msg-2"));
    }

    #[test]
    fn a_stand_in_must_be_on_this_machine() {
        assert!(loopback("http://127.0.0.1:8123"));
        assert!(loopback("http://localhost:8123/"));
        assert!(loopback("http://[::1]:8123"));
        assert!(!loopback("https://api.sendblue.co"));
        assert!(!loopback("http://127.0.0.1.evil.example"));
        assert!(!loopback(""));
    }

    #[test]
    fn markdown_becomes_plain_text() {
        let flat = plain_text("## Done\n\nI **fixed** the `build` and [pushed](/repos/x)\n\n- one\n- two");
        assert!(!flat.contains("**") && !flat.contains('`') && !flat.contains('#'));
        assert!(flat.contains("fixed the build and pushed (/repos/x)"), "{flat}");
        assert!(flat.contains("• one"), "{flat}");
    }

    #[test]
    fn long_answers_are_split_on_whole_lines() {
        let text = (1..=400).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let parts = chunks(&text);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.chars().count() <= CHUNK + 1));
        assert_eq!(parts.join("\n"), text);
    }

    fn assistant_with(events: Vec<crate::personal::PersonalEvent>, tasks: Vec<crate::personal::PersonalTask>, messages: Vec<PersonalMessage>) -> PersonalAssistant {
        let mut assistant: PersonalAssistant = serde_json::from_value(json!({
            "id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,
            "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
            "messages":[],"events":[],"tasks":[]
        })).unwrap();
        assistant.events = events;
        assistant.tasks = tasks;
        assistant.messages = messages;
        assistant
    }

    fn event(id: &str, request_id: &str, source: EventSource) -> crate::personal::PersonalEvent {
        crate::personal::PersonalEvent {
            id: id.into(), request_id: request_id.into(), source, received_at: 0,
            state: crate::personal::EventState::Done, attempts: 0, error: None,
            spend_approved: false, computer_started: false, admin_started: false, saved_reply: None,
        }
    }

    fn message_from(id: &str, event_id: &str, role: &str, text: &str) -> PersonalMessage {
        serde_json::from_value(json!({"id": id, "role": role, "kind": "chat", "text": text, "at": 0, "eventId": event_id})).unwrap()
    }

    fn state_owning(request: &str) -> State {
        State { requests: vec![request.to_owned()], ..State::default() }
    }

    #[test]
    fn only_the_phones_own_events_reply_back() {
        let from_phone = request_for("msg-1");
        let assistant = assistant_with(
            vec![
                event("pe-1", &from_phone, EventSource::Human { text: "Ship it".into(), view_context: None }),
                event("pe-2", "deck-1", EventSource::Human { text: "Typed in Deck".into(), view_context: None }),
                // A Deck message that happens to look like ours is still Deck's.
                event("pe-4", "sendblue:deadbeef", EventSource::Human { text: "Typed in Deck".into(), view_context: None }),
                event("pe-3", "internal:consolidate:pe-1", EventSource::Internal { what: "consolidate:pe-1".into() }),
            ],
            vec![],
            vec![
                message_from("m-1", "pe-1", "assistant", "On it."),
                message_from("m-2", "pe-2", "assistant", "Deck only."),
                message_from("m-3", "pe-3", "assistant", "The helpers finished."),
                message_from("m-4", "pe-1", "human", "Thanks"),
                message_from("m-5", "pe-4", "assistant", "Not yours."),
            ],
        );
        let state = state_owning(&from_phone);
        let tracked = tracked(&assistant, &state);
        let queued: Vec<String> = pending(&assistant, &tracked, &state).into_iter().map(|out| out.id).collect();
        assert_eq!(queued, ["m-1", "m-3"]);
        // Already texted, or given up on, stays put.
        let queued = pending(&assistant, &tracked, &State { sent: vec!["m-1".into()], ..state.clone() });
        assert_eq!(queued.iter().map(|out| out.id.as_str()).collect::<Vec<_>>(), ["m-3"]);
        let queued = pending(&assistant, &tracked, &State { unclear: vec!["m-1".into()], ..state.clone() });
        assert_eq!(queued.iter().map(|out| out.id.as_str()).collect::<Vec<_>>(), ["m-3"]);
    }

    #[test]
    fn nothing_from_before_the_bridge_was_switched_on_is_texted() {
        let from_phone = request_for("msg-1");
        let assistant = assistant_with(
            vec![event("pe-1", &from_phone, EventSource::Human { text: "Ship it".into(), view_context: None })],
            vec![],
            vec![message_from("m-1", "pe-1", "assistant", "On it.")],
        );
        let tracked = tracked(&assistant, &state_owning(&from_phone));
        assert_eq!(pending(&assistant, &tracked, &State::default()).len(), 1);
        // Every message here is stamped 0, so a bridge switched on now has
        // nothing of its own to text.
        let started = State { started_at: 1, ..state_owning(&from_phone) };
        assert!(pending(&assistant, &tracked, &started).is_empty(), "history is never re-texted");
    }

    #[test]
    fn an_answer_that_stopped_at_an_approval_is_texted() {
        let from_phone = request_for("msg-1");
        let mut approval = message_from("m-9", "pe-1", "system", "Run `rm -rf build` in ~/apex?");
        approval.kind = "approval".into();
        approval.at = 1;
        let other = message_from("m-8", "pe-1", "system", "Memory: saved 2 facts.");
        let assistant = assistant_with(
            vec![event("pe-1", &from_phone, EventSource::Human { text: "Clean up".into(), view_context: None })],
            vec![],
            vec![approval, other],
        );
        let tracked = tracked(&assistant, &state_owning(&from_phone));
        let queued = pending(&assistant, &tracked, &State::default());
        assert_eq!(queued.len(), 1, "{queued:?}");
        assert_eq!(queued[0].id, "m-9");
        assert!(queued[0].text.starts_with("Waiting for your OK in Deck: Run `rm -rf build`"), "{}", queued[0].text);
    }

    #[test]
    fn reports_for_a_phone_question_come_back_to_the_phone() {
        let from_phone = request_for("msg-9");
        let task: crate::personal::PersonalTask = serde_json::from_value(json!({
            "id":"t-1","goal":"Look it up","completionCriteria":[],"targetHost":"h","fromEvent":"pe-1",
            "maxAttempts":2,"createdAt":0,"updatedAt":0,"class":"read","kind":"helper","runsDone":0,"receipts":[],"status":"done"
        })).unwrap();
        let mut report = message_from("m-9", "pe-2", "assistant", "Here is what I found.");
        report.at = 1;
        let assistant = assistant_with(
            vec![
                event("pe-1", &from_phone, EventSource::Human { text: "Check it".into(), view_context: None }),
                event("pe-2", "internal:report:t-1", EventSource::Internal { what: "report:t-1".into() }),
            ],
            vec![task],
            vec![report],
        );
        let state = state_owning(&from_phone);
        let tracked = tracked(&assistant, &state);
        assert!(tracked.contains("pe-2"));
        assert_eq!(pending(&assistant, &tracked, &State { started_at: 1, ..state }).len(), 1);
    }

    #[test]
    fn state_round_trips_and_stays_bounded() {
        let dir = std::env::temp_dir().join(format!("sendblue-state-{}-{}", std::process::id(), now()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        let mut state = State::default();
        for n in 0..(MAX_SEEN + 10) {
            push_bounded(&mut state.seen, format!("msg-{n}"), MAX_SEEN);
        }
        push_bounded(&mut state.seen, "msg-5".into(), MAX_SEEN);
        push_bounded(&mut state.attempted, "m-1#0".into(), MAX_ATTEMPTED);
        push_bounded(&mut state.unclear, "m-2".into(), MAX_SENT);
        assert_eq!(state.seen.len(), MAX_SEEN);
        assert_eq!(state.seen.iter().filter(|id| *id == "msg-5").count(), 1);
        write_state(&path, &state).unwrap();
        assert_eq!(read_state(&path), state);
        // A damaged file starts clean instead of wedging the bridge.
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(read_state(&path), State::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn watermarks_are_iso_and_parse_back() {
        let at = 1_767_225_600_000;
        assert_eq!(millis(&iso(at)), Some(at));
    }

    #[test]
    fn settings_live_on_the_assistant_not_in_a_prompt() {
        let mut assistant = assistant_with(vec![], vec![], vec![]);
        let cfg = Configure { sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Urgent };
        assistant.save_sendblue(&cfg).unwrap();
        assert_eq!(assistant.sendblue(), cfg);
        assistant.save_sendblue(&Configure::default()).unwrap();
        assert!(assistant.extra.get("sendblue").is_none());
        assert_eq!(assistant.sendblue(), Configure::default());
    }

    // ---------------------------------------------------------------- the wire
    //
    // A stand-in for Sendblue, on a real socket: it replies with canned
    // responses in order and records what was asked of it, so the tests below
    // check the request that would have gone to Sendblue, not a mock of my own
    // code.

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Clone, Debug)]
    struct Recorded {
        method: String,
        path: String,
        body: String,
    }

    struct Mock {
        base: String,
        seen: Arc<std::sync::Mutex<Vec<Recorded>>>,
    }

    impl Mock {
        fn requests(&self) -> Vec<Recorded> {
            self.seen.lock().unwrap().clone()
        }
        fn posts(&self) -> Vec<Recorded> {
            self.requests().into_iter().filter(|request| request.method == "POST").collect()
        }
        fn gets(&self) -> Vec<Recorded> {
            self.requests().into_iter().filter(|request| request.method == "GET").collect()
        }
    }

    /// One canned reply: status, extra headers, body.
    fn reply(status: u16, headers: &[(&str, &str)], body: String) -> (u16, Vec<(String, String)>, String) {
        (status, headers.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(), body)
    }

    async fn server(responses: Vec<(u16, Vec<(String, String)>, String)>) -> Mock {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a local port");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = seen.clone();
        tokio::spawn(async move {
            let mut queue = std::collections::VecDeque::from(responses);
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut body_from = None;
                let mut length = 0;
                loop {
                    let read = match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => read,
                    };
                    buffer.extend_from_slice(&chunk[..read]);
                    if body_from.is_none() {
                        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buffer[..end]).to_ascii_lowercase();
                            length = head.lines().find_map(|line| line.strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                            body_from = Some(end + 4);
                        }
                    }
                    if body_from.is_some_and(|from| buffer.len() >= from + length) {
                        break;
                    }
                }
                let Some(from) = body_from else { continue };
                let head = String::from_utf8_lossy(&buffer[..from]).to_string();
                let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let path = parts.next().unwrap_or_default().to_owned();
                let body = String::from_utf8_lossy(&buffer[from..]).to_string();
                recorded.lock().unwrap().push(Recorded { method, path, body });
                let (status, headers, body) = queue.pop_front().unwrap_or_else(|| reply(200, &[], "{}".into()));
                let extra: String = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
                let written = format!("HTTP/1.1 {status} X\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = socket.write_all(written.as_bytes()).await;
                let _ = socket.flush().await;
            }
        });
        Mock { base, seen }
    }

    fn listing(messages: Value) -> String {
        json!({ "status": "OK", "data": messages, "pagination": { "total": 1 } }).to_string()
    }

    fn queued() -> String {
        json!({ "status": "QUEUED", "message_handle": "out-1" }).to_string()
    }

    /// A text that just arrived.
    fn inbound(handle: &str, text: &str) -> Value {
        inbound_at(handle, text, now())
    }

    fn inbound_at(handle: &str, text: &str, at: u64) -> Value {
        json!({
            "is_outbound": false, "service": "iMessage", "group_id": null,
            "from_number": OWNER, "sendblue_number": "+15551234567",
            "message_handle": handle, "content": text, "date_sent": iso(at),
        })
    }

    fn with(message: Value, key: &str, value: Value) -> Value {
        let mut copy = message.as_object().cloned().unwrap_or_default();
        copy.insert(key.into(), value);
        Value::Object(copy)
    }

    /// A host with one assistant, its keys saved on this machine, and texting
    /// switched on. Holds the key-store lock, so it owns the store and the
    /// base-URL variable for as long as it lives.
    struct Bridge {
        _guard: std::sync::MutexGuard<'static, ()>,
        host: Arc<Host>,
        dir: PathBuf,
    }

    impl Drop for Bridge {
        fn drop(&mut self) {
            std::env::remove_var("SENDBLUE_API_BASE");
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn bridge_to(base: &str, enabled: bool, local_only: bool) -> Bridge {
        let guard = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        std::env::set_var("SENDBLUE_API_BASE", base);
        let dir = std::env::temp_dir().join(format!("sendblue-{}-{}", std::process::id(), now()));
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("host-id"), "h").unwrap();
        apex_adapters::keys::use_file(&data);
        apex_adapters::keys::save(KEY_ID, "key-id").unwrap();
        apex_adapters::keys::save(KEY_SECRET, "secret").unwrap();
        let host = crate::Host::new(crate::HostPaths { data: data.clone(), downloads: None }, tokio::runtime::Handle::current());
        let assistant: PersonalAssistant = serde_json::from_value(json!({
            "id":"a","name":"Alfred","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,
            "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
            "messages":[],"events":[],"tasks":[],"privacy":{"localOnly":local_only},
            "sendblue":{"sendblueNumber":"+15551234567","ownerNumber":OWNER,"enabled":enabled,"notices":"off"}
        })).unwrap();
        host.store().save_personal(&crate::personal::PersonalDocument { version: 1, assistants: vec![assistant], extra: Default::default() }).unwrap();
        // As if texting had been switched on long ago: this window is fair game.
        let path = host.data_dir().join("sendblue").join("a.json");
        write_state(&path, &State { watermark: Some("2020-01-01T00:00:00Z".into()), ..State::default() }).unwrap();
        Bridge { _guard: guard, host, dir }
    }

    impl Bridge {
        fn state(&self) -> State {
            read_state(&self.host.data_dir().join("sendblue").join("a.json"))
        }
        fn set_state(&self, state: &State) {
            write_state(&self.host.data_dir().join("sendblue").join("a.json"), state).unwrap();
        }
        fn events(&self) -> Vec<crate::personal::PersonalEvent> {
            self.host.personal_get("a").unwrap().events
        }
        fn answer(&self, event: &str, text: &str) {
            let at = now();
            self.host.change_assistant("a", |assistant| {
                assistant.post("assistant", "chat", text.into(), None, Some(event.to_owned()), at);
                Ok(())
            }).unwrap();
        }
    }

    #[tokio::test]
    async fn a_text_from_the_owner_arrives_once_and_nothing_else_does() {
        let mock = server(vec![
            reply(200, &[], listing(json!([
                inbound("msg-1", "Ship it"),
                // Same handle again: one poll repeated must not answer twice.
                inbound("msg-1", "Ship it"),
                with(inbound("msg-2", "hi"), "service", json!("SMS")),
                with(inbound("msg-3", "let me in"), "from_number", json!("+15550000000")),
                with(inbound("msg-4", "Love it"), "content", json!("Loved \u{201c}delete the old builds\u{201d}")),
            ]))),
        ])
        .await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        let events = fixture.events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].request_id, request_for("msg-1"));
        assert!(matches!(&events[0].source, EventSource::Human { text, .. } if text == "Ship it"));
        let asked = fixture.host.personal_get("a").unwrap().messages;
        assert!(asked.iter().any(|message| message.role == "human" && message.text == "Ship it"));
        // The sender and the service are judged here, not by the query, and the
        // query still asks for the oldest first.
        let request = &mock.gets()[0];
        for filter in ["is_outbound=false", "sendblue_number=%2B15551234567", "created_at_gte=2020-01-01T00", "order_direction=asc"] {
            assert!(request.path.contains(filter), "missing {filter} in {}", request.path);
        }
        assert!(!request.path.contains("from_number="), "the sender is decided in code: {}", request.path);
        assert!(!request.path.contains("service="), "the service is decided in code: {}", request.path);

        // A second pass re-reads the same window and must not answer again.
        let again = server(vec![reply(200, &[], listing(json!([inbound("msg-1", "Ship it")])))]).await;
        std::env::set_var("SENDBLUE_API_BASE", &again.base);
        fixture.host.personal_sendblue_pass().await;
        assert_eq!(fixture.events().len(), 1, "a repeated handle is not a second request");
        drop(fixture);
    }

    #[tokio::test]
    async fn answers_go_back_to_the_phone_and_deck_typed_messages_do_not() {
        let mock = server(vec![
            reply(200, &[], listing(json!([]))),
            reply(200, &[], queued()),
        ])
        .await;
        let fixture = bridge_to(&mock.base, true, false).await;
        let request = request_for("msg-7");
        fixture.host.personal_send_with_context("a", &request, "What broke?", None).unwrap();
        fixture.host.personal_send_with_context("a", "deck-1", "What broke?", None).unwrap();
        fixture.set_state(&State { requests: vec![request], ..fixture.state() });
        let (phone, deck) = (fixture.events()[0].id.clone(), fixture.events()[1].id.clone());
        fixture.answer(&phone, "**The build** failed on `main`.");
        fixture.answer(&deck, "Deck only.");

        fixture.host.personal_sendblue_pass().await;

        let posted = mock.posts();
        assert_eq!(posted.len(), 1, "only the phone's question is texted back: {posted:?}");
        assert!(posted[0].path.starts_with("/api/send-message"));
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert_eq!(body["number"], json!(OWNER));
        assert_eq!(body["from_number"], json!("+15551234567"));
        assert_eq!(body["content"], json!("The build failed on main."), "markdown is flattened before it is texted");
        drop(fixture);
    }

    #[tokio::test]
    async fn an_answer_that_stopped_at_an_approval_is_texted_anyway() {
        let mock = server(vec![
            reply(200, &[], listing(json!([]))),
            reply(200, &[], queued()),
        ])
        .await;
        let fixture = bridge_to(&mock.base, true, false).await;
        let request = request_for("msg-7");
        fixture.host.personal_send_with_context("a", &request, "Clean the build folder", None).unwrap();
        fixture.set_state(&State { requests: vec![request], ..fixture.state() });
        let event = fixture.events()[0].id.clone();
        let at = now();
        fixture.host.change_assistant("a", |assistant| {
            assistant.post("system", "approval", "Run `rm -rf build` in ~/apex?".into(), None, Some(event), at);
            Ok(())
        }).unwrap();

        // Notices are off, and it still goes out.
        fixture.host.personal_sendblue_pass().await;
        let posted = mock.posts();
        assert_eq!(posted.len(), 1, "{posted:?}");
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert!(body["content"].as_str().is_some_and(|text| text.starts_with("Waiting for your OK in Deck: ")), "{body}");
        drop(fixture);
    }

    #[tokio::test]
    async fn a_rate_limit_backs_off_and_shows_why() {
        let mock = server(vec![reply(429, &[("retry-after", "7")], json!({ "status": "ERROR", "error_message": "Rate limit reached" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("Rate limit reached")), "{status:?}");
        assert!(fixture.state().retry_at > now() + 3_000, "the wait Sendblue asked for is honoured");
        // Nothing is asked again inside that window.
        fixture.host.personal_sendblue_pass().await;
        assert_eq!(mock.requests().len(), 1);
        drop(fixture);
    }

    #[tokio::test]
    async fn local_only_paused_and_archived_all_stop_the_wire() {
        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, true, true).await;
        fixture.host.personal_sendblue_pass().await;
        assert!(mock.requests().is_empty(), "local-only mode never opens a socket");
        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("Local-only")), "{status:?}");
        // Nor does a test text leave the machine.
        let refused = fixture.host.clone().personal_sendblue_test("a").await.unwrap_err();
        assert!(refused.contains("Local-only"), "{refused}");
        assert!(mock.requests().is_empty());
        drop(fixture);

        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.change_assistant("a", |assistant| {
            assistant.paused = true;
            Ok(())
        }).unwrap();
        fixture.host.personal_sendblue_pass().await;
        assert!(mock.requests().is_empty(), "a paused assistant answers nothing");
        drop(fixture);
    }

    #[tokio::test]
    async fn another_machine_does_not_answer_this_line() {
        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.change_assistant("a", |assistant| {
            assistant.host_id = "somewhere-else".into();
            Ok(())
        }).unwrap();
        fixture.host.personal_sendblue_pass().await;
        assert!(mock.requests().is_empty(), "one owner per line: this isn't the assistant's machine");
        drop(fixture);
    }

    #[tokio::test]
    async fn switching_texting_on_never_answers_old_texts() {
        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, false, false).await;
        fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Off,
        }).await.unwrap();
        let state = fixture.state();
        let watermark = state.watermark.expect("the window starts at the moment it was switched on");
        assert!(millis(&watermark).is_some_and(|at| at + 60_000 > now()), "{watermark}");
        assert!(state.started_at + 60_000 > now(), "nothing older than the switch is texted back");
        assert_eq!(state.retry_at, 0, "a backoff from before is cleared");
        drop(fixture);
    }

    #[tokio::test]
    async fn a_bad_key_is_reported_where_the_panel_can_show_it() {
        let mock = server(vec![reply(401, &[], json!({ "status": "ERROR", "error_message": "Invalid API key" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.personal_sendblue_pass().await;
        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert_eq!(status.last_error.as_deref(), Some("Invalid API key"));
        drop(fixture);
    }

    #[tokio::test]
    async fn only_urgent_notices_are_texted_and_only_once() {
        let mock = server(vec![reply(200, &[], queued())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Urgent,
        }).await.unwrap();
        let notice = |id: &str, text: &str, urgent: bool| crate::personal::Notice {
            id: id.into(), text: text.into(), task_id: None, question: None, urgent,
            at: 0, deliver_at: 0, delivered_at: None, seen_at: None, fingerprint: format!("f-{id}"),
        };
        let notices = vec![
            ("a".to_string(), notice("n-1", "The build finished.", false)),
            ("a".to_string(), notice("n-2", "The deploy failed.", true)),
        ];
        fixture.host.personal_sendblue_notices(notices.clone()).await;
        fixture.host.personal_sendblue_notices(notices).await;

        let posted = mock.posts();
        assert_eq!(posted.len(), 1, "one urgent notice, texted once: {posted:?}");
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert_eq!(body["content"], json!("The deploy failed."));
        drop(fixture);
    }

    // ------------------------------------------------------------- the fixes

    #[tokio::test]
    async fn changing_only_the_notices_never_re_texts_what_was_sent() {
        let mock = server(vec![reply(200, &[], listing(json!([]))), reply(200, &[], queued())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.set_state(&State {
            requests: vec![request_for("msg-1")], sent: vec!["m-old".into()], seen: vec!["msg-1".into()],
            watermark: Some("2026-01-01T00:00:00Z".into()), ..fixture.state()
        });
        fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Urgent,
        }).await.unwrap();
        let state = fixture.state();
        assert_eq!(state.sent, ["m-old"], "a notices change is not a restart");
        assert_eq!(state.seen, ["msg-1"]);
        assert_eq!(state.watermark.as_deref(), Some("2026-01-01T00:00:00Z"));
        drop(fixture);
    }

    #[tokio::test]
    async fn a_failed_part_is_reported_and_never_sent_again() {
        let first = server(vec![
            reply(200, &[], listing(json!([]))),
            reply(400, &[], json!({ "status": "DECLINED", "error_reason": "Message was blocked" }).to_string()),
        ]).await;
        let fixture = bridge_to(&first.base, true, false).await;
        let request = request_for("msg-7");
        fixture.host.personal_send_with_context("a", &request, "What broke?", None).unwrap();
        fixture.set_state(&State { requests: vec![request], ..fixture.state() });
        let event = fixture.events()[0].id.clone();
        fixture.answer(&event, "The build failed.");

        fixture.host.personal_sendblue_pass().await;

        assert_eq!(first.posts().len(), 1, "one attempt: {:?}", first.posts());
        let state = fixture.state();
        let said = fixture.host.personal_get("a").unwrap().messages.last().unwrap().id.clone();
        assert_eq!(state.unclear, [said], "the reply is marked may not have arrived");
        assert!(state.sent.is_empty());
        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert_eq!(status.undelivered, 1);
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("Message was blocked")), "{status:?}");
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("may not have arrived")), "{status:?}");

        // A later pass does not try it again, and nothing else is texted.
        let second = server(vec![reply(200, &[], listing(json!([])))]).await;
        std::env::set_var("SENDBLUE_API_BASE", &second.base);
        fixture.host.personal_sendblue_pass().await;
        assert!(second.posts().is_empty(), "a failed send is never repeated: {:?}", second.posts());
        assert_eq!(first.posts().len(), 1);
        drop(fixture);
    }

    #[tokio::test]
    async fn a_text_that_arrived_while_offline_is_not_run_late() {
        let old = now() - 30 * 60_000;
        let mock = server(vec![
            reply(200, &[], listing(json!([inbound_at("msg-late", "Delete the old builds", old)]))),
            reply(200, &[], queued()),
        ]).await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        assert!(fixture.events().is_empty(), "nothing runs late: {:?}", fixture.events());
        let posted = mock.posts();
        assert_eq!(posted.len(), 1, "{posted:?}");
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert!(body["content"].as_str().is_some_and(|text| text.contains("I was offline")), "{body}");
        assert!(fixture.state().seen.contains(&"msg-late".to_owned()));

        // A second poll of the same backlog says nothing again.
        let again = server(vec![reply(200, &[], listing(json!([inbound_at("msg-late", "Delete the old builds", old)])))]).await;
        std::env::set_var("SENDBLUE_API_BASE", &again.base);
        fixture.host.personal_sendblue_pass().await;
        assert!(again.posts().is_empty(), "no second apology: {:?}", again.posts());
        drop(fixture);
    }

    #[tokio::test]
    async fn a_message_from_an_apple_id_email_is_reported() {
        let mock = server(vec![reply(200, &[], listing(json!([
            with(inbound("msg-email", "Ship it"), "from_number", json!("tyler@example.com")),
        ]))) ]).await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        assert!(fixture.events().is_empty());
        let status = fixture.host.personal_sendblue_status("a").unwrap();
        let ignored = status.last_ignored.expect("the panel can say why");
        assert!(ignored.contains("tyler@example.com") && ignored.contains("Apple ID"), "{ignored}");
        drop(fixture);
    }

    #[tokio::test]
    async fn a_declined_send_shows_sendblues_reason() {
        let mock = server(vec![reply(400, &[], json!({ "status": "DECLINED", "error_key": "OPT_OUT", "error_reason": "Recipient has not opted in" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        let handle = send_text(&mock.base, &Keys { id: "k".into(), secret: "s".into() }, &Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Off,
        }, OWNER, "hi", "apex-test").await.unwrap_err();
        assert!(handle.contains("not opted in"), "{handle}");
        drop(fixture);
    }

    #[tokio::test]
    async fn an_answer_that_cannot_be_read_is_an_error_not_an_empty_inbox() {
        let mock = server(vec![reply(200, &[], json!({ "status": "OK" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.personal_sendblue_pass().await;
        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("no message list")), "{status:?}");
        drop(fixture);
    }

    #[tokio::test]
    async fn the_window_reaches_back_a_little_so_nothing_slips_between_polls() {
        let sent_at = now();
        let mock = server(vec![reply(200, &[], listing(json!([inbound_at("msg-1", "Ship it", sent_at)]))) ]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.personal_sendblue_pass().await;
        let watermark = fixture.state().watermark.expect("a watermark");
        let at = millis(&watermark).expect("iso");
        assert_eq!(at, sent_at - OVERLAP_MS, "{watermark}");
        drop(fixture);
    }

    #[tokio::test]
    async fn a_rejected_text_is_answered_instead_of_dropped() {
        let mock = server(vec![
            reply(200, &[], listing(json!([inbound("msg-big", &"x".repeat(25_000))]))),
            reply(200, &[], queued()),
        ]).await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        assert!(fixture.events().is_empty(), "nothing ran");
        let posted = mock.posts();
        assert_eq!(posted.len(), 1, "{posted:?}");
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert!(body["content"].as_str().is_some_and(|text| text.contains("I couldn't take that")), "{body}");
        assert!(fixture.state().seen.contains(&"msg-big".to_owned()));
        drop(fixture);
    }

    #[tokio::test]
    async fn a_line_another_assistant_already_answers_is_refused() {
        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        let other: PersonalAssistant = serde_json::from_value(json!({
            "id":"b","name":"Bert","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,
            "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
            "messages":[],"events":[],"tasks":[],
            "sendblue":{"sendblueNumber":"+15551234567","ownerNumber":"+15551112222","enabled":true,"notices":"off"}
        })).unwrap();
        fixture.host.change_assistant("a", |_| Ok(())).unwrap();
        fixture.host.store().save_personal(&crate::personal::PersonalDocument {
            version: 1,
            assistants: vec![fixture.host.personal_get("a").unwrap(), other],
            extra: Default::default(),
        }).unwrap();
        let refused = fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Off,
        }).await.unwrap_err();
        assert!(refused.contains("Bert") && refused.contains("+15551234567"), "{refused}");
        drop(fixture);
    }

    #[test]
    fn the_pass_flag_is_released_even_after_a_panic() {
        let schedule = Schedule::default();
        assert!(schedule.begin());
        assert!(!schedule.begin(), "one pass at a time");
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _running = Running(&schedule);
            let running: &Schedule = &schedule;
            let flag = running.running.load(Ordering::SeqCst);
            assert!(flag);
            panic!("a bad pass");
        }));
        assert!(caught.is_err());
        assert!(schedule.begin(), "the next pass runs");
    }

    #[tokio::test]
    async fn each_assistant_gets_its_own_state_lock() {
        let dir = std::env::temp_dir().join(format!("sendblue-locks-{}-{}", std::process::id(), now()));
        std::fs::create_dir_all(&dir).unwrap();
        let host = crate::Host::new(crate::HostPaths { data: dir.clone(), downloads: None }, tokio::runtime::Handle::current());
        assert!(Arc::ptr_eq(&host.sendblue_lock("a"), &host.sendblue_lock("a")));
        assert!(!Arc::ptr_eq(&host.sendblue_lock("a"), &host.sendblue_lock("b")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
