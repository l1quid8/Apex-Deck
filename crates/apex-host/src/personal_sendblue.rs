//! Sendblue (iMessage) as a second way to talk to one assistant.
//!
//! Polling, not a webhook: `GET /api/v2/messages` is filtered to this line and
//! this owner, so nothing has to be exposed to the internet and the whole thing
//! stops the moment `privacy.local_only` goes on, the assistant is paused or
//! archived, or this machine isn't the assistant's home.
//!
//! A text arrives as `EventSource::Human` with request id `sendblue:<handle>`,
//! so it carries exactly the authority a typed message carries on that
//! assistant — no more. What makes that safe is everything around it, not the
//! prompt: iMessage only (SMS senders can be faked), exact E.164 match on the
//! owner's number, no group threads, no tapbacks, no history replay, and a
//! handle remembered across restarts so a duplicate poll is never a second
//! request. Replies only go back for events that came from Sendblue, so
//! anything typed in Deck stays in Deck.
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

use crate::personal::{now, EventSource, Notice, PersonalAssistant, PersonalMessage};
use crate::Host;

pub const KEY_ID: &str = "SENDBLUE_API_KEY_ID";
pub const KEY_SECRET: &str = "SENDBLUE_API_SECRET_KEY";

/// Where Sendblue's API lives. `SENDBLUE_API_BASE` overrides it so tests (and
/// anyone proxying the API) can point at a local stand-in.
const DEFAULT_BASE: &str = "https://api.sendblue.co";
/// One poll every five seconds. Sendblue allows 100 requests per 10 seconds,
/// so this uses about 2% of that.
const POLL_MS: u64 = 5_000;
/// Handles remembered so a replayed poll is never a second request.
const MAX_SEEN: usize = 2_000;
/// Messages remembered as already texted.
const MAX_SENT: usize = 1_000;
/// Longest single text. iMessage holds more; short texts arrive better.
const CHUNK: usize = 3_000;
/// Replies sent per pass, so one long backlog can't burn the rate limit.
const PER_PASS: usize = 6;

/// How notices reach the phone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum NoticeMode {
    #[default]
    Off,
    Urgent,
}

/// The assistant's own Sendblue settings. Not secret: both numbers, whether the
/// bridge is on, and which notices get mirrored.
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
    /// The user switched the bridge on.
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
struct State {
    /// `created_at_gte` for the next poll, ISO 8601 UTC.
    #[serde(default)]
    watermark: Option<String>,
    /// Message handles already answered or deliberately dropped.
    #[serde(default)]
    seen: Vec<String>,
    /// Message ids and notice keys already texted.
    #[serde(default)]
    sent: Vec<String>,
    #[serde(default)]
    last_poll_at: Option<u64>,
    #[serde(default)]
    last_error: Option<String>,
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
    std::env::var("SENDBLUE_API_BASE").ok().map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE.to_owned())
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
pub(crate) fn classify(message: &Value, owner: &str) -> Inbound {
    let text_field = |name: &str| message.get(name).and_then(Value::as_str);
    let flag = |name: &str| message.get(name).and_then(Value::as_bool);
    // iMessage only. SMS sender ids can be faked; RCS is even looser.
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
    Inbound::Text(text.to_owned())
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

/// Sendblue's own complaint, when it sends one.
fn complaint(status: u16, body: &Value) -> String {
    for path in [&["error_message"][..], &["message"][..], &["error_detail"][..], &["error", "message"][..], &["data", "error_message"][..]] {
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
        _ => format!("Sendblue answered {status}."),
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers.get(reqwest::header::RETRY_AFTER).and_then(|value| value.to_str().ok()).and_then(|value| value.trim().parse::<u64>().ok())
}

/// Inbound texts since `watermark`, newest last. A rate limit comes back as
/// status 429 with the delay Sendblue asked for.
pub(crate) async fn list_inbound(base: &str, keys: &Keys, cfg: &Configure, watermark: &str) -> Result<Vec<Value>, Fetch> {
    let client = client().map_err(|error| Fetch { status: 0, retry_after: None, error })?;
    let response = client
        .get(format!("{base}/api/v2/messages"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .query(&[
            ("is_outbound", "false"),
            ("sendblue_number", cfg.sendblue_number.as_str()),
            ("from_number", cfg.owner_number.as_str()),
            ("service", "iMessage"),
            ("created_at_gte", watermark),
            ("order_by", "createdAt"),
            ("order_direction", "asc"),
            ("limit", "50"),
        ])
        .send()
        .await
        .map_err(|error| Fetch { status: 0, retry_after: None, error: format!("Could not reach Sendblue: {error}") })?;
    let status = response.status().as_u16();
    let wait = retry_after(response.headers());
    let raw = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
    if status >= 300 || body.get("status").and_then(Value::as_str) == Some("ERROR") {
        return Err(Fetch { status, retry_after: wait, error: complaint(status, &body) });
    }
    let data = body.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(data)
}

/// One plain text. `Idempotency-Key` is derived from what is being sent, so a
/// retry after a crash never texts twice.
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
    if status >= 300 || body.get("status").and_then(Value::as_str) == Some("ERROR") {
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
/// order, and each part's key is its own, so a retry repeats nothing.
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

/// Events whose answer belongs on the phone: the ones that came from Sendblue,
/// plus the follow-ups (`report:` and `consolidate:`) that finish them.
pub(crate) fn tracked(assistant: &PersonalAssistant) -> HashSet<String> {
    let mut tracked: HashSet<String> = assistant
        .events
        .iter()
        .filter(|event| event.request_id.starts_with("sendblue:"))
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

/// Assistant messages for those events that haven't been texted yet.
pub(crate) fn pending(assistant: &PersonalAssistant, tracked: &HashSet<String>, sent: &[String]) -> Vec<PersonalMessage> {
    assistant
        .messages
        .iter()
        .filter(|message| message.role == "assistant")
        .filter(|message| message.event_id.as_deref().is_some_and(|event| tracked.contains(event)))
        .filter(|message| !sent.iter().any(|id| id == &message.id))
        .filter(|message| !message.text.trim().is_empty())
        .take(PER_PASS)
        .cloned()
        .collect()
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
    crate::plain_file::save(path, state)
}

impl Host {
    fn sendblue_path(&self, assistant_id: &str) -> PathBuf {
        self.data_dir().join("sendblue").join(format!("{}.json", safe_name(assistant_id)))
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
        }
    }

    pub fn personal_sendblue_status(&self, assistant_id: &str) -> Result<Status, String> {
        let assistant = self.personal_get(assistant_id)?;
        let local = self.local_host_id().ok();
        Ok(self.sendblue_status_of(&assistant, local.as_deref()))
    }

    /// Save the numbers and switches. Turning the bridge on — or changing
    /// either number — starts the poll from now, so old texts are never
    /// answered.
    pub fn personal_sendblue_configure(&self, assistant_id: &str, input: Configure) -> Result<Status, String> {
        let sendblue_number = e164(&input.sendblue_number)
            .ok_or("The Sendblue number must be an E.164 phone number, like +15551234567.")?;
        let owner_number = e164(&input.owner_number).ok_or("Your number must be an E.164 phone number, like +15551234567.")?;
        if input.enabled && sendblue_number == owner_number {
            return Err("The Sendblue line and your own number have to be different.".into());
        }
        let cfg = Configure { sendblue_number, owner_number, enabled: input.enabled, notices: input.notices };
        let previous = self.personal_get(assistant_id).map(|assistant| Configure::load(&assistant))?;
        let restart = !previous.enabled || previous.sendblue_number != cfg.sendblue_number || previous.owner_number != cfg.owner_number
            || previous.notices != cfg.notices;
        self.change_assistant(assistant_id, |assistant| assistant.save_sendblue(&cfg))?;
        if restart {
            let path = self.sendblue_path(assistant_id);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("Could not save the Sendblue settings: {error}"))?;
            }
            let fresh = State { watermark: if cfg.enabled { Some(iso(now())) } else { None }, ..State::default() };
            write_state(&path, &fresh)?;
            self.sendblue.wake(0);
        }
        self.personal_sendblue_status(assistant_id)
    }

    /// Forget the numbers and everything remembered about the line. The keys
    /// stay until the panel removes them.
    pub fn personal_sendblue_disconnect(&self, assistant_id: &str) -> Result<Status, String> {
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
        let cfg = Configure::load(&assistant);
        if !cfg.ready() {
            return Err("Save both phone numbers in Connections first.".into());
        }
        let keys = Keys::load().ok_or("Save the Sendblue API key ID and secret key first.")?;
        let at = now();
        let text = format!("{} here. Your iMessage bridge is connected.", assistant.name);
        let handle = send_text(&base(), &keys, &cfg, &cfg.owner_number, &text, &format!("apex-test-{assistant_id}-{at}")).await
            .map_err(|error| format!("Sendblue didn't take the test text: {error}"))?;
        let path = self.sendblue_path(assistant_id);
        let mut state = read_state(&path);
        state.last_error = None;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        write_state(&path, &state)?;
        Ok(TestReceipt { number: cfg.owner_number, message_handle: handle })
    }

    /// One pass over every assistant with Sendblue on. Called by the worker
    /// loop; harmless to call by hand in a test.
    pub async fn personal_sendblue_pass(self: &Arc<Self>) {
        if !self.sendblue.begin() {
            return;
        }
        let at = now();
        let assistants = match self.personal_list() {
            Ok(assistants) => assistants,
            Err(error) => {
                eprintln!("Sendblue: {error}");
                self.sendblue.end();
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
        }
        self.sendblue.end();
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

    async fn sendblue_poll(self: &Arc<Self>, assistant: &PersonalAssistant, cfg: &Configure, path: &PathBuf) -> Result<(), String> {
        let mut state = read_state(path);
        if let Some(why) = self.sendblue_paused(assistant) {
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
        let mut latest = state.watermark.clone().unwrap_or_else(|| watermark.clone());
        for message in messages {
            let handle = message.get("message_handle").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            if let Some(at) = message.get("date_sent").or_else(|| message.get("date_created")).and_then(Value::as_str).and_then(millis) {
                if millis(&latest).map_or(true, |current| at > current) {
                    latest = iso(at);
                }
            }
            if handle.is_empty() || state.seen.iter().any(|seen| seen == &handle) {
                continue;
            }
            match classify(&message, &owner) {
                Inbound::Drop => {}
                Inbound::Media => {
                    // One acknowledgement, never a blank request for the model.
                    let key = format!("apex-media-{}-{handle}", safe_name(&assistant.id));
                    if let Err(error) = send_text(&base(), &keys, cfg, &owner, "Text only for now.", &key).await {
                        state.last_error = Some(error);
                    }
                }
                Inbound::Text(text) => {
                    let request = format!("sendblue:{}", handle.replace(':', "-"));
                    match self.personal_send_with_context(&assistant.id, &request, &text, None) {
                        Ok(_) => self.personal_wake.notify_one(),
                        Err(error) => state.last_error = Some(error),
                    }
                }
            }
            push_bounded(&mut state.seen, handle, MAX_SEEN);
        }
        state.watermark = Some(latest);
        state.last_poll_at = Some(now());
        state.misses = 0;
        state.retry_at = 0;
        write_state(path, &state)?;
        self.sendblue_deliver(assistant, cfg, path).await
    }

    /// Text the answers whose questions came from the phone. Deck-typed
    /// messages never come through here, because only Sendblue events are
    /// tracked.
    async fn sendblue_deliver(self: &Arc<Self>, assistant: &PersonalAssistant, cfg: &Configure, path: &PathBuf) -> Result<(), String> {
        let Some(keys) = Keys::load() else { return Ok(()) };
        let mut state = read_state(path);
        let tracked = tracked(assistant);
        if tracked.is_empty() {
            return Ok(());
        }
        let mut remaining = PER_PASS;
        for message in pending(assistant, &tracked, &state.sent) {
            if remaining == 0 {
                break;
            }
            let text = plain_text(&message.text);
            if text.is_empty() {
                push_bounded(&mut state.sent, message.id.clone(), MAX_SENT);
                continue;
            }
            let mut sent_any = false;
            for (index, part) in chunks(&text).into_iter().enumerate() {
                let key = format!("apex-{}-{}-{index}", safe_name(&assistant.id), safe_name(&message.id));
                match send_text(&base(), &keys, cfg, &cfg.owner_number, &part, &key).await {
                    Ok(_) => sent_any = true,
                    Err(error) => {
                        state.last_error = Some(error);
                        write_state(path, &state)?;
                        return Ok(());
                    }
                }
                remaining = remaining.saturating_sub(1);
            }
            if sent_any {
                push_bounded(&mut state.sent, message.id.clone(), MAX_SENT);
            }
        }
        write_state(path, &state)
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
        // SMS and RCS sender ids can be faked.
        assert_eq!(classify(&message(json!({"service": "SMS"})), OWNER), Inbound::Drop);
        assert_eq!(classify(&message(json!({"service": "RCS"})), OWNER), Inbound::Drop);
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

    #[test]
    fn only_the_phones_own_events_reply_back() {
        let assistant = assistant_with(
            vec![
                event("pe-1", "sendblue:msg-1", EventSource::Human { text: "Ship it".into(), view_context: None }),
                event("pe-2", "deck-1", EventSource::Human { text: "Typed in Deck".into(), view_context: None }),
                event("pe-3", "internal:consolidate:pe-1", EventSource::Internal { what: "consolidate:pe-1".into() }),
            ],
            vec![],
            vec![
                message_from("m-1", "pe-1", "assistant", "On it."),
                message_from("m-2", "pe-2", "assistant", "Deck only."),
                message_from("m-3", "pe-3", "assistant", "The helpers finished."),
                message_from("m-4", "pe-1", "human", "Thanks"),
            ],
        );
        let tracked = tracked(&assistant);
        let queued = pending(&assistant, &tracked, &[]);
        let ids: Vec<&str> = queued.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m-1", "m-3"]);
        // Already texted ones stay put.
        let queued = pending(&assistant, &tracked, &["m-1".to_owned()]);
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].id, "m-3");
    }

    #[test]
    fn reports_for_a_phone_question_come_back_to_the_phone() {
        let task: crate::personal::PersonalTask = serde_json::from_value(json!({
            "id":"t-1","goal":"Look it up","completionCriteria":[],"targetHost":"h","fromEvent":"pe-1",
            "maxAttempts":2,"createdAt":0,"updatedAt":0,"class":"read","kind":"helper","runsDone":0,"receipts":[],"status":"done"
        })).unwrap();
        let assistant = assistant_with(
            vec![
                event("pe-1", "sendblue:msg-9", EventSource::Human { text: "Check it".into(), view_context: None }),
                event("pe-2", "internal:report:t-1", EventSource::Internal { what: "report:t-1".into() }),
            ],
            vec![task],
            vec![message_from("m-9", "pe-2", "assistant", "Here is what I found.")],
        );
        let tracked = tracked(&assistant);
        assert!(tracked.contains("pe-2"));
        assert_eq!(pending(&assistant, &tracked, &[]).len(), 1);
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

    fn inbound(handle: &str, text: &str, at: &str) -> Value {
        json!({
            "is_outbound": false, "service": "iMessage", "group_id": null,
            "from_number": OWNER, "sendblue_number": "+15551234567",
            "message_handle": handle, "content": text, "date_sent": at,
        })
    }

    /// A host with one assistant, its keys saved on this machine, and the
    /// bridge switched on. Holds the key-store lock, so it owns the store and
    /// the base-URL variable for as long as it lives.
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
        // As if the bridge had been switched on long ago: history from before is fair game.
        let path = host.data_dir().join("sendblue").join("a.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_state(&path, &State { watermark: Some("2020-01-01T00:00:00Z".into()), ..State::default() }).unwrap();
        Bridge { _guard: guard, host, dir }
    }

    fn saved_events(host: &Host) -> Vec<crate::personal::PersonalEvent> {
        host.personal_get("a").unwrap().events
    }

    #[tokio::test]
    async fn a_text_from_the_owner_arrives_once_and_nothing_else_does() {
        let mock = server(vec![
            reply(200, &[], listing(json!([
                inbound("msg-1", "Ship it", "2026-01-01T00:00:01Z"),
                // Same handle again: one poll repeated must not answer twice.
                inbound("msg-1", "Ship it", "2026-01-01T00:00:01Z"),
                inbound("msg-2", "hi", "2026-01-01T00:00:02Z").as_object().map(|base| {
                    let mut copy = base.clone();
                    copy.insert("service".into(), json!("SMS"));
                    Value::Object(copy)
                }).unwrap(),
                inbound("msg-3", "let me in", "2026-01-01T00:00:03Z").as_object().map(|base| {
                    let mut copy = base.clone();
                    copy.insert("from_number".into(), json!("+15550000000"));
                    Value::Object(copy)
                }).unwrap(),
            ]))),
        ])
        .await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        let events = saved_events(&fixture.host);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].request_id, "sendblue:msg-1");
        assert!(matches!(&events[0].source, EventSource::Human { text, .. } if text == "Ship it"));
        let asked = fixture.host.personal_get("a").unwrap().messages;
        assert!(asked.iter().any(|message| message.role == "human" && message.text == "Ship it"));
        // The filters went to Sendblue, so the account isn't asked for things it would only drop.
        let request = &mock.requests()[0];
        for filter in ["is_outbound=false", "service=iMessage", "from_number=%2B15559876543", "sendblue_number=%2B15551234567", "created_at_gte=2020-01-01T00"] {
            assert!(request.path.contains(filter), "missing {filter} in {}", request.path);
        }

        // A second pass re-reads the same window and must not answer again.
        let again = server(vec![reply(200, &[], listing(json!([inbound("msg-1", "Ship it", "2026-01-01T00:00:01Z")]))) ]).await;
        std::env::set_var("SENDBLUE_API_BASE", &again.base);
        fixture.host.personal_sendblue_pass().await;
        assert_eq!(saved_events(&fixture.host).len(), 1, "a repeated handle is not a second request");
        drop(fixture);
    }

    #[tokio::test]
    async fn answers_go_back_to_the_phone_and_deck_typed_messages_do_not() {
        let mock = server(vec![
            reply(200, &[], listing(json!([]))),
            reply(200, &[], json!({ "status": "QUEUED", "message_handle": "out-1" }).to_string()),
        ])
        .await;
        let fixture = bridge_to(&mock.base, true, false).await;
        // One question typed on the phone, one typed in Deck, both answered.
        fixture.host.personal_send_with_context("a", "sendblue:msg-7", "What broke?", None).unwrap();
        fixture.host.personal_send_with_context("a", "deck-1", "What broke?", None).unwrap();
        let (phone, deck) = (saved_events(&fixture.host)[0].id.clone(), saved_events(&fixture.host)[1].id.clone());
        fixture.host.change_assistant("a", |assistant| {
            let at = now();
            assistant.post("assistant", "chat", "**The build** failed on `main`.".into(), None, Some(phone), at);
            assistant.post("assistant", "chat", "Deck only.".into(), None, Some(deck), at);
            Ok(())
        }).unwrap();

        fixture.host.personal_sendblue_pass().await;

        let posted: Vec<Recorded> = mock.requests().into_iter().filter(|request| request.method == "POST").collect();
        assert_eq!(posted.len(), 1, "only the phone's question is texted back: {posted:?}");
        assert!(posted[0].path.starts_with("/api/send-message"));
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert_eq!(body["number"], json!(OWNER));
        assert_eq!(body["from_number"], json!("+15551234567"));
        assert_eq!(body["content"], json!("The build failed on main."), "markdown is flattened before it is texted");
        drop(fixture);
    }

    #[tokio::test]
    async fn a_rate_limit_backs_off_and_shows_why() {
        let mock = server(vec![reply(429, &[("retry-after", "7")], json!({ "status": "ERROR", "error_message": "Rate limit reached" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;

        fixture.host.personal_sendblue_pass().await;

        let status = fixture.host.personal_sendblue_status("a").unwrap();
        assert!(status.last_error.as_deref().is_some_and(|error| error.contains("Rate limit reached")), "{status:?}");
        let state = read_state(&fixture.host.sendblue_path("a"));
        assert!(state.retry_at > now() + 3_000, "the wait Sendblue asked for is honoured");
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
    async fn switching_the_bridge_on_never_answers_old_texts() {
        let mock = server(vec![]).await;
        let fixture = bridge_to(&mock.base, false, false).await;
        std::fs::remove_file(fixture.host.sendblue_path("a")).unwrap();
        let status = fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Off,
        }).unwrap();
        assert!(status.configured && status.enabled);
        let state = read_state(&fixture.host.sendblue_path("a"));
        let watermark = state.watermark.expect("the window starts at the moment it was switched on");
        assert!(millis(&watermark).is_some_and(|at| at + 60_000 > now()));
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
        let mock = server(vec![reply(200, &[], json!({ "status": "QUEUED" }).to_string())]).await;
        let fixture = bridge_to(&mock.base, true, false).await;
        fixture.host.personal_sendblue_configure("a", Configure {
            sendblue_number: "+15551234567".into(), owner_number: OWNER.into(), enabled: true, notices: NoticeMode::Urgent,
        }).unwrap();
        let notice = |id: &str, text: &str, urgent: bool| (crate::personal::Notice {
            id: id.into(), text: text.into(), task_id: None, question: None, urgent,
            at: 0, deliver_at: 0, delivered_at: None, seen_at: None, fingerprint: format!("f-{id}"),
        });
        let notices = vec![
            ("a".to_string(), notice("n-1", "The build finished.", false)),
            ("a".to_string(), notice("n-2", "The deploy failed.", true)),
        ];
        fixture.host.personal_sendblue_notices(notices.clone()).await;
        fixture.host.personal_sendblue_notices(notices).await;

        let posted: Vec<Recorded> = mock.requests().into_iter().filter(|request| request.method == "POST").collect();
        assert_eq!(posted.len(), 1, "one urgent notice, texted once: {posted:?}");
        let body: Value = serde_json::from_str(&posted[0].body).unwrap();
        assert_eq!(body["content"], json!("The deploy failed."));
        drop(fixture);
    }
}
