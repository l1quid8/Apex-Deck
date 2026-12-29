use super::{gmail_content, google_token, header, OperationSpec, Value};
use reqwest::{Client, RequestBuilder, Response};
use std::time::Duration;

pub(super) const THREAD: &str = "gmail.thread";
pub(super) const METADATA: &str = "drive.metadata";

pub(crate) async fn bounded_body(mut response: Response, limit: usize) -> Result<Vec<u8>, String> {
    let too_large = "The response is too large to read safely.";
    if response.content_length().is_some_and(|len| len > limit as u64) {
        return Err(too_large.into());
    }
    let mut content = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "The read was interrupted.")? {
        if chunk.len() > limit - content.len() {
            return Err(too_large.into());
        }
        content.extend_from_slice(&chunk);
    }
    Ok(content)
}

fn target(spec: &OperationSpec) -> Result<&str, String> {
    let [id] = spec.argv.as_slice() else { return Err("Choose one message thread or file.".into()) };
    if id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || (spec.tool == METADATA && matches!(b, b'-' | b'_')))
    {
        return Err("Use the thread or file ID returned by a search.".into());
    }
    Ok(id)
}

fn request(client: &Client, tool: &str, id: &str) -> Result<RequestBuilder, String> {
    match tool {
        THREAD => Ok(client
            .get(format!("https://gmail.googleapis.com/gmail/v1/users/me/threads/{id}"))
            .query(&[("format", "full")])),
        METADATA => Ok(client
            .get(format!("https://www.googleapis.com/drive/v3/files/{id}"))
            .query(&[("fields", "id,name,mimeType,size,modifiedTime,trashed,webViewLink")])),
        _ => Err("Choose a supported read.".into()),
    }
}

fn present(tool: &str, id: &str, body: Value) -> Result<String, String> {
    if body.get("id").and_then(Value::as_str) != Some(id) {
        return Err("The response belongs to a different file or conversation.".into());
    }
    if tool == METADATA {
        let field = |key: &str| body[key].as_str().unwrap_or("Unavailable");
        let trash = match body["trashed"].as_bool() {
            Some(true) => "In Trash",
            Some(false) => "Active",
            None => "Unavailable",
        };
        return Ok(format!(
            "Drive file {id}\nName: {}\nType: {}\nSize in bytes: {}\nModified: {}\nStatus: {trash}\nLink: {}",
            field("name"),
            field("mimeType"),
            field("size"),
            field("modifiedTime"),
            field("webViewLink")
        ));
    }
    let messages =
        body["messages"].as_array().filter(|m| !m.is_empty()).ok_or("No messages were returned in this thread.")?;
    let mut text = format!("Gmail thread {id}. {} messages in total, newest first.\n", messages.len());
    for message in messages.iter().rev().take(20) {
        if message["threadId"].as_str() != Some(id) {
            return Err("A message did not belong to the requested thread.".into());
        }
        let body = gmail_content(message);
        text.push_str(&format!(
            "\nMessage {}\nFrom: {}\nDate: {}\nSubject: {}\n\n{}\n",
            message["id"].as_str().unwrap_or("unknown"),
            header(message, "From"),
            header(message, "Date"),
            header(message, "Subject"),
            body
        ));
        if text.len() > super::MAX_TEXT {
            break;
        }
    }
    if messages.len() > 20 || text.len() > super::super::EXCERPT_BYTES {
        text.insert_str(0, "Partial thread. Some text or older messages omitted.\n");
    }
    Ok(text)
}

pub(super) fn validate(spec: &OperationSpec) -> Result<(), String> {
    target(spec).map(|_| ())
}

pub(super) async fn run(spec: &OperationSpec) -> Result<(i32, String), String> {
    let id = target(spec)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("apex-deck-assistant")
        .build()
        .map_err(|_| "Could not open this connector.")?;
    let request = request(&client, &spec.tool, id)?;
    let token = google_token().await?;
    let response = request.bearer_auth(token).send().await.map_err(|_| "Could not reach Google.")?;
    if !response.status().is_success() {
        return Err(format!(
            "Google could not read this item (HTTP {}). Check access to the requested item.",
            response.status().as_u16()
        ));
    }
    let bytes = bounded_body(response, if spec.tool == THREAD { 4 * 1024 * 1024 } else { 256 * 1024 }).await?;
    let body = serde_json::from_slice(&bytes).map_err(|_| "Google returned an unreadable response.")?;
    Ok((0, present(&spec.tool, id, body)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn scoped_reads_build_one_google_get_and_reject_mixed_item_responses() {
        let client = Client::new();
        for (tool, id, url) in [
            (THREAD, "f123", "https://gmail.googleapis.com/gmail/v1/users/me/threads/f123"),
            (METADATA, "file_42", "https://www.googleapis.com/drive/v3/files/file_42"),
        ] {
            let mut op = OperationSpec {
                tool: tool.into(),
                host: "owner".into(),
                cwd: String::new(),
                plan: None,
                argv: vec![id.into()],
            };
            let built = request(&client, tool, target(&op).unwrap()).unwrap().build().unwrap();
            assert_eq!(built.method(), reqwest::Method::GET);
            assert_eq!(built.url().as_str().split('?').next(), Some(url));
            assert!(built.body().is_none());
            assert!(present(tool, id, json!({"id":"elsewhere"})).is_err());
            for invalid in [vec![], vec![id.into(), "second".into()], vec!["bad/id".into()], vec!["../other".into()]] {
                op.argv = invalid;
                assert!(validate(&op).is_err());
            }
        }
        let metadata = present(
            METADATA,
            "file_42",
            json!({"id":"file_42","name":"Quote","size":"42","trashed":false,"credentials":"ignored"}),
        )
        .unwrap();
        assert!(metadata.contains("Quote") && metadata.contains("42") && !metadata.contains("ignored"));
        let part =
            json!({"mimeType":"text/plain","headers":[{"name":"SUBJECT","value":"Quote"}],"body":{"data":"SGVsbG8="}});
        let thread = present(
            THREAD,
            "f123",
            json!({"id":"f123","messages":[{"id":"a","threadId":"f123","payload":part},
            {"id":"b","threadId":"f123","snippet":"Latest"}]}),
        )
        .unwrap();
        assert!(thread.contains("Quote") && thread.contains("Hello") && thread.find("Latest") < thread.find("Hello"));
        assert!(thread.contains("Snippet only. Message body unavailable.\nLatest"));
        assert_eq!(thread.matches("Snippet only.").count(), 1);
        assert!(present(THREAD, "f123", json!({"id":"f123","messages":[{"threadId":"other"}]})).is_err());
    }

    #[test]
    fn partial_thread_label_survives_the_actual_receipt_cutoff() {
        use crate::personal_worker::{excerpt, EXCERPT_BYTES};
        let evidence = |size| {
            let value = json!({"id":"t","messages":[{"threadId":"t","snippet":"x".repeat(size)}]});
            present(THREAD, "t", value).unwrap()
        };
        let exact = EXCERPT_BYTES - evidence(1).len() + 1;
        let full = evidence(exact);
        assert_eq!(full.len(), EXCERPT_BYTES);
        assert!(!full.contains("Partial thread."));
        let saved = excerpt(&evidence(exact + 1));
        assert!(saved.starts_with("Partial thread.") && saved.ends_with("… (cut)"));
        assert!(saved.contains("Snippet only."));
    }

    #[test]
    fn thread_reports_missing_bodies_and_distinguishes_total_count_from_visible_evidence() {
        let messages: Vec<_> = (0..21).map(|i| json!({"id":format!("msg{i}"),"threadId":"t"})).collect();
        let thread = present(THREAD, "t", json!({"id":"t","messages":messages})).unwrap();
        assert!(thread.starts_with("Partial thread.") && thread.contains("21 messages in total"));
        assert_eq!(thread.matches("Message body unavailable.").count(), 20);
        assert!(thread.contains("Message msg20") && !thread.contains("Message msg0"));
        let long = json!({"id":"t","messages":[{"threadId":"t","id":"old"},
            {"threadId":"t","id":"new","snippet":"€".repeat(super::super::MAX_TEXT)}]});
        let clipped = super::super::cut(present(THREAD, "t", long).unwrap());
        assert!(clipped.starts_with("Partial thread.") && clipped.ends_with("… (cut)"));
        assert!(clipped.contains("Message new") && !clipped.contains("Message old"));
        assert!(!clipped.contains('�'));
    }
}
