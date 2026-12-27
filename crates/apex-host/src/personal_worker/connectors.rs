//! Connected apps, read-only: GitHub, Gmail and Google Drive, plus the
//! assistant's own browser. Each call is one operation through the gateway,
//! like a command. What comes back is external content: it's shown and
//! quoted as evidence, and it can never start a task or approve anything,
//! because only the user's own events do that.
//!
//! Credentials stay in this machine's key store and never reach a prompt:
//! `GITHUB_TOKEN` for GitHub, and `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`
//! and `GOOGLE_REFRESH_TOKEN` (read-only scopes) for Gmail and Drive.

pub(super) mod reads;

use serde::Serialize;
use serde_json::Value;

use super::ToolRun;
use crate::personal::OperationSpec;

pub const TOOLS: &[(&str, &str)] = &[
    ("github.get", "GitHub REST GET, read-only. argv: [\"/repos/OWNER/REPO/pulls?state=open\"]"),
    ("gmail.search", "Search Gmail, read-only. argv: [\"from:alice newer_than:7d\"]"),
    (reads::THREAD, "Read a Gmail conversation. argv: [\"THREAD_ID\"]"),
    ("gmail.read", "Read one Gmail message as text. argv: [\"MESSAGE_ID\"]"),
    ("drive.search", "Search Google Drive by text, read-only. argv: [\"quarterly report\"]"),
    (reads::METADATA, "Drive file details only. argv: [\"FILE_ID\"]"),
    ("drive.read", "Read one Drive file as text. argv: [\"FILE_ID\"]"),
    ("document.read", "Isolated static document reader. argv: [\"https://example.com\"]"),
    ("browser.open", "Open a web page in your own browser and read its text; follows saved assistant access. argv: [\"https://example.com\"]"),
];
const MAX_TEXT: usize = 48 * 1024;

pub fn known(name: &str) -> bool {
    TOOLS.iter().any(|(tool, _)| *tool == name)
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Connector {
    pub kind: String,
    pub connected: bool,
    /// Key names to save to connect it. Values never leave this machine.
    pub keys: Vec<String>,
}

fn key(name: &str) -> Option<String> {
    apex_adapters::keys::lookup(name).filter(|value| !value.trim().is_empty())
}

pub fn status() -> Vec<Connector> {
    let google = ["GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET", "GOOGLE_REFRESH_TOKEN"];
    let google_ok = google.iter().all(|k| key(k).is_some());
    vec![
        Connector { kind: "github".into(), connected: key("GITHUB_TOKEN").is_some(), keys: vec!["GITHUB_TOKEN".into()] },
        Connector { kind: "gmail".into(), connected: google_ok, keys: google.iter().map(|s| s.to_string()).collect() },
        Connector { kind: "drive".into(), connected: google_ok, keys: google.iter().map(|s| s.to_string()).collect() },
        Connector { kind: "document".into(), connected: true, keys: vec![] },
        Connector { kind: "sandbox".into(), connected: true, keys: vec![] },
        Connector { kind: "browser".into(), connected: super::browser::available(), keys: vec![] },
    ]
}

/// The tools the model may propose right now, with how to call them.
pub fn available() -> Vec<(&'static str, &'static str)> {
    let on: Vec<String> = status().into_iter().filter(|c| c.connected).map(|c| c.kind).collect();
    TOOLS.iter().filter(|(tool, _)| on.iter().any(|kind| tool.starts_with(&format!("{kind}.")))).copied().collect()
}

fn cut(text: String) -> String {
    if text.len() <= MAX_TEXT {
        return text;
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) { end -= 1; }
    format!("{}\n… (cut)", &text[..end])
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("apex-deck-assistant")
        .build()
        .map_err(|e| e.to_string())
}

async fn get_json(request: reqwest::RequestBuilder) -> Result<(u16, Value), String> {
    let response = request.send().await.map_err(|e| format!("The request failed: {e}"))?;
    let status = response.status().as_u16();
    let body = response.text().await.map_err(|e| e.to_string())?;
    Ok((status, serde_json::from_str(&body).unwrap_or(Value::String(body))))
}

fn arg(spec: &OperationSpec) -> Result<&str, String> {
    spec.argv.first().map(String::as_str).filter(|a| !a.trim().is_empty()).ok_or_else(|| "It needs one argument.".into())
}

pub(super) fn scoped_read(tool: &str) -> bool {
    matches!(tool, reads::THREAD | reads::METADATA | "document.read")
}

pub(super) fn verified_read<'a>(task: &'a super::PersonalTask, host: &str) -> Option<&'a super::OperationReceipt> {
    let op = task.operation.as_ref()?;
    if !scoped_read(&op.tool) || op.host != host || task.target_host != host
        || task.status != super::TaskStatus::Done || task.deleted_at.is_some() {
        return None;
    }
    task.receipts.last().filter(|r| r.phase == super::OpPhase::Verified && r.params_hash == op.hash()
        && r.exit_code == Some(0) && r.finished_at.is_some())
}

pub(super) fn validate(spec: &OperationSpec) -> Result<(), String> {
    match spec.tool.as_str() {
        reads::THREAD | reads::METADATA => reads::validate(spec),
        "document.read" => super::browser::reader::validate(spec).map(|_| ()),
        _ => Ok(()),
    }
}

pub async fn run(spec: &OperationSpec) -> Result<ToolRun, String> {
    let (code, text) = match spec.tool.as_str() {
        "github.get" => github(arg(spec)?).await?,
        "gmail.search" => gmail_search(arg(spec)?).await?,
        "gmail.read" => gmail_read(arg(spec)?).await?,
        reads::THREAD | reads::METADATA => reads::run(spec).await?,
        "document.read" => super::browser::reader::run(spec).await?,
        "drive.search" => drive_search(arg(spec)?).await?,
        "drive.read" => drive_read(arg(spec)?).await?,
        "browser.open" => super::browser::open_text(arg(spec)?).await?,
        other => return Err(format!("{other} isn't a connector.")),
    };
    Ok(ToolRun { exit_code: code, output: cut(text) })
}

/// A path on api.github.com. GET only, so nothing on GitHub can change.
async fn github(path: &str) -> Result<(i32, String), String> {
    let token = key("GITHUB_TOKEN").ok_or("GitHub isn't connected: save a GITHUB_TOKEN on this machine.")?;
    let path = path.trim();
    if !path.starts_with('/') || path.contains("://") || path.contains("..") {
        return Err("Give a GitHub API path like /repos/OWNER/REPO/issues.".into());
    }
    let (status, body) = get_json(client()?.get(format!("https://api.github.com{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")).await?;
    Ok((if status < 300 { 0 } else { i32::from(status) }, serde_json::to_string_pretty(&slim(body)).unwrap_or_default()))
}

/// Drop GitHub's bulky URL fields so more of what matters fits.
fn slim(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.into_iter()
            .filter(|(k, _)| !(k.ends_with("_url") && k != "html_url") && k != "node_id" && k != "_links" && k != "reactions")
            .map(|(k, v)| (k, slim(v))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(slim).collect()),
        other => other,
    }
}

/// A fresh Google access token from the saved refresh token.
async fn google_token() -> Result<String, String> {
    let (Some(id), Some(secret), Some(refresh)) = (key("GOOGLE_CLIENT_ID"), key("GOOGLE_CLIENT_SECRET"), key("GOOGLE_REFRESH_TOKEN")) else {
        return Err("Google isn't connected: connect it from the assistant's Connections on the Mac.".into());
    };
    let (status, body) = get_json(client()?.post("https://oauth2.googleapis.com/token").form(&[
        ("client_id", id.as_str()), ("client_secret", secret.as_str()), ("refresh_token", refresh.as_str()), ("grant_type", "refresh_token"),
    ])).await?;
    if status >= 300 {
        return Err(format!("Google refused the saved sign-in ({status}). Connect Google again."));
    }
    body["access_token"].as_str().map(str::to_owned).ok_or_else(|| "Google didn't return an access token.".into())
}

fn header<'a>(message: &'a Value, name: &str) -> &'a str {
    message["payload"]["headers"].as_array().into_iter().flatten()
        .find(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .and_then(|h| h["value"].as_str()).unwrap_or("")
}

async fn gmail_search(query: &str) -> Result<(i32, String), String> {
    let token = google_token().await?;
    let http = client()?;
    let (status, list) = get_json(http.get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(&token).query(&[("q", query), ("maxResults", "10")])).await?;
    if !(200..300).contains(&status) {
        return Err(format!("Gmail search failed (HTTP {status})."));
    }
    gmail_matches(&list, |id| {
        get_json(http.get(format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{id}"))
            .bearer_auth(&token).query(&[("format", "metadata"), ("metadataHeaders", "From"), ("metadataHeaders", "Subject"), ("metadataHeaders", "Date")]))
    }).await
}

async fn gmail_matches<F>(list: &Value, mut fetch: impl FnMut(&str) -> F) -> Result<(i32, String), String>
where
    F: std::future::Future<Output = Result<(u16, Value), String>>,
{
    let messages = match list.get("messages") {
        Some(Value::Array(messages)) => messages.as_slice(),
        None if list["resultSizeEstimate"] == 0 => &[],
        _ => return Err("Gmail returned an unreadable search result.".into()),
    };
    if messages.is_empty() {
        return Ok((0, "No messages matched.".into()));
    }
    let total = messages.len().min(10);
    let mut out = Vec::new();
    for item in messages.iter().take(total) {
        let Some(id) = item["id"].as_str().filter(|id| gmail_id(id)) else { continue };
        let Ok((200..=299, message)) = fetch(id).await else { continue };
        if message["id"] != item["id"] || (item.get("threadId").is_some() && message["threadId"] != item["threadId"]) {
            continue;
        }
        let from = header(&message, "From");
        let date = header(&message, "Date");
        let subject = header(&message, "Subject");
        let snippet = message["snippet"].as_str().unwrap_or("");
        if [from, date, subject, snippet].iter().all(|field| field.trim().is_empty()) {
            continue;
        }
        let thread = message["threadId"].as_str().unwrap_or("unavailable");
        out.push(format!("id {id}  thread {thread}\nFrom: {from}\nDate: {date}\nSubject: {subject}\nSnippet: {snippet}\n"));
    }
    if out.is_empty() {
        return Err("Gmail found matches but couldn't load any message details.".into());
    }
    let missing = total - out.len();
    if missing > 0 {
        out.insert(0, format!("Partial Gmail results. Message details unavailable for {missing} of {total} matches."));
    }
    Ok((0, out.join("\n")))
}

fn gmail_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn base64url(data: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data.trim_end_matches('='))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
}

/// The first text/plain part of a message, else its text/html with tags dropped.
fn body_text(part: &Value) -> Option<String> {
    let mime = part["mimeType"].as_str().unwrap_or("");
    if mime == "text/plain" {
        return part["body"]["data"].as_str().map(base64url);
    }
    for child in part["parts"].as_array().into_iter().flatten() {
        if let Some(text) = body_text(child) { return Some(text); }
    }
    (mime == "text/html").then(|| part["body"]["data"].as_str().map(|d| strip_tags(&base64url(d)))).flatten()
}

pub(crate) fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for c in html.chars() {
        match c { '<' => in_tag = true, '>' => { in_tag = false; out.push(' ') } _ if !in_tag => out.push(c), _ => {} }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn gmail_content(message: &Value) -> String {
    if let Some(text) = body_text(&message["payload"]).filter(|s| !s.trim().is_empty()) {
        return text;
    }
    match message["snippet"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(snippet) => format!("Snippet only. Message body unavailable.\n{snippet}"),
        None => "Message body unavailable.".into(),
    }
}

async fn gmail_read(id: &str) -> Result<(i32, String), String> {
    if !gmail_id(id) {
        return Err("That isn't a Gmail message id.".into());
    }
    let token = google_token().await?;
    let (status, message) = get_json(client()?.get(format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{id}"))
        .bearer_auth(token).query(&[("format", "full")])).await?;
    if status >= 300 {
        return Ok((i32::from(status), message.to_string()));
    }
    let body = gmail_content(&message);
    Ok((0, format!("From: {}\nTo: {}\nDate: {}\nSubject: {}\n\n{body}", header(&message,"From"), header(&message,"To"), header(&message,"Date"), header(&message,"Subject"))))
}

async fn drive_search(text: &str) -> Result<(i32, String), String> {
    let token = google_token().await?;
    let escaped = text.replace('\\', "\\\\").replace('\'', "\\'");
    let (status, body) = get_json(client()?.get("https://www.googleapis.com/drive/v3/files").bearer_auth(token).query(&[
        ("q", format!("fullText contains '{escaped}' and trashed = false").as_str()),
        ("pageSize", "10"),
        ("fields", "files(id,name,mimeType,modifiedTime,webViewLink)"),
    ])).await?;
    if status >= 300 {
        return Ok((i32::from(status), body.to_string()));
    }
    let lines: Vec<String> = body["files"].as_array().into_iter().flatten().map(|f| format!(
        "id {}  {}  ({}, modified {})", f["id"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or(""), f["mimeType"].as_str().unwrap_or(""), f["modifiedTime"].as_str().unwrap_or(""),
    )).collect();
    Ok((0, if lines.is_empty() { "No files matched.".into() } else { lines.join("\n") }))
}

async fn drive_read(id: &str) -> Result<(i32, String), String> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("That isn't a Drive file id.".into());
    }
    let token = google_token().await?;
    let http = client()?;
    let (status, meta) = get_json(http.get(format!("https://www.googleapis.com/drive/v3/files/{id}")).bearer_auth(&token).query(&[("fields", "name,mimeType,size")])).await?;
    if status >= 300 {
        return Ok((i32::from(status), meta.to_string()));
    }
    let mime = meta["mimeType"].as_str().unwrap_or("");
    let request = if mime.starts_with("application/vnd.google-apps.") {
        let export = if mime.ends_with("spreadsheet") { "text/csv" } else { "text/plain" };
        http.get(format!("https://www.googleapis.com/drive/v3/files/{id}/export")).query(&[("mimeType", export)])
    } else if mime.starts_with("text/") || mime == "application/json" {
        http.get(format!("https://www.googleapis.com/drive/v3/files/{id}")).query(&[("alt", "media")])
    } else {
        return Ok((0, format!("{} is a {mime} file, which I can't read as text.", meta["name"].as_str().unwrap_or(id))));
    };
    let response = request.bearer_auth(&token).send().await.map_err(|e| e.to_string())?;
    let code = response.status().as_u16();
    let text = response.text().await.map_err(|e| e.to_string())?;
    Ok((if code < 300 { 0 } else { i32::from(code) }, format!("{}\n\n{text}", meta["name"].as_str().unwrap_or(id))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::future::ready;

    #[tokio::test]
    async fn gmail_search_keeps_only_matching_metadata_and_distinguishes_failure_from_no_matches() {
        let items = json!({"messages":[{"id":"a"},{"id":"b"},{"id":"c"},{"id":"d","threadId":"thread"},{"id":"e"},{"id":"f"}]});
        let (code, text) = gmail_matches(&items, |id| ready(match id {
            "a" => Ok((403, json!({"id":"a","snippet":"private error"}))),
            "b" => Err("private connection error".into()),
            "c" => Ok((200, json!({"id":"another","snippet":"private message"}))),
            "d" => Ok((200, json!({"id":"d","threadId":"other","snippet":"private thread"}))),
            "e" => Ok((200, json!({"id":"e"}))),
            "f" => Ok((200, json!({"id":"f","threadId":"valid","snippet":"Quote"}))),
            _ => unreachable!(),
        })).await.unwrap();
        assert_eq!(code, 0);
        assert!(text.starts_with("Partial Gmail results.") && text.contains("5 of 6"));
        assert!(text.contains("id f  thread valid") && text.contains("Snippet: Quote"));
        assert!(!text.contains("private"));
        let failed = gmail_matches(&items, |_| ready(Ok((404, json!({"error":"private"}))))).await.unwrap_err();
        assert!(failed.contains("couldn't load") && !failed.contains("private"));
        let empty = gmail_matches(&json!({"resultSizeEstimate":0}), |_| async { unreachable!() }).await.unwrap();
        assert_eq!(empty, (0, "No messages matched.".into()));
        assert!(gmail_matches(&json!({"messages":false}), |_| async { unreachable!() }).await.is_err());
    }

    #[tokio::test]
    async fn gmail_search_never_expands_the_metadata_window() {
        let items: Vec<_> = (0..12).map(|i| json!({"id":i.to_string()})).collect();
        let mut fetched = 0;
        let (_, text) = gmail_matches(&json!({"messages":items}), |id| {
            fetched += 1;
            ready(Ok((200, json!({"id":id, "payload":{"headers":[{"name":"Subject","value":"Quote"}]}}))))
        }).await.unwrap();
        assert_eq!(fetched, 10);
        assert_eq!(text.matches("Subject: Quote").count(), 10);
        assert!(!text.contains("unavailable for"));
    }
}
