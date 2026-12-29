use crate::personal::OperationSpec;
use crate::personal_sendblue_media::PublicDocument;
use crate::personal_worker::connectors::reads::bounded_body;
use quick_xml::{events::Event, Reader};
use reqwest::Response;

const MAX_DOCUMENT: usize = 512 * 1024;
const INVALID: &str = "This document doesn't contain readable UTF-8 text.";

pub(crate) fn validate(spec: &OperationSpec) -> Result<PublicDocument, String> {
    let [raw] = spec.argv.as_slice() else { return Err("Choose one public HTTPS document.".into()) };
    if raw.trim() != raw || raw.chars().any(char::is_control) || raw.contains('\\') {
        return Err("Check the document address.".into());
    }
    PublicDocument::parse(raw).map_err(|_| "Choose a public HTTPS document without sign-in details.".into())
}

fn html_text(input: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().check_end_names = false;
    reader.config_mut().allow_unmatched_ends = true;
    reader.config_mut().allow_dangling_amp = true;
    let mut text = String::new();
    let mut hidden: Option<String> = None;
    loop {
        let event = reader.read_event().map_err(|_| INVALID)?;
        match event {
            Event::Eof if hidden.is_some() => return Err(INVALID.into()),
            Event::Eof => break,
            Event::End(tag) => {
                if hidden.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag.name().as_ref())) {
                    hidden = None;
                }
                text.push(' ');
            }
            _ if hidden.is_some() => {}
            Event::Start(tag) => {
                let tag = tag.name().as_ref().to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "script" | "style" | "noscript" | "template" | "iframe" | "form" | "svg" | "object"
                ) {
                    hidden = Some(tag);
                }
                text.push(' ');
            }
            Event::Text(value) => text.push_str(value.as_ref()),
            Event::GeneralRef(name) => {
                if let Some(c) = name.resolve_char_ref().map_err(|_| INVALID)? {
                    text.push(c);
                } else {
                    let name = name.as_ref();
                    match name {
                        "lt" => text.push('<'),
                        "gt" => text.push('>'),
                        "amp" => text.push('&'),
                        "quot" => text.push('"'),
                        "apos" => text.push('\''),
                        "nbsp" => text.push(' '),
                        _ => {
                            text.push('&');
                            text.push_str(name);
                            text.push(';');
                        }
                    }
                }
            }
            _ => text.push(' '),
        }
    }
    Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

async fn present(response: Response) -> Result<String, String> {
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "The document reader stopped at HTTP {}. It won't follow redirects or sign in.",
            response.status().as_u16()
        ));
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut fields = mime.split(';').map(str::trim);
    let kind = fields.next().unwrap_or("");
    if !matches!(kind, "text/html" | "text/plain" | "text/markdown") {
        return Err("The document reader accepts HTML, Markdown or plain text.".into());
    }
    if fields
        .filter_map(|p| p.split_once('='))
        .any(|(k, v)| k.trim() == "charset" && !matches!(v.trim().trim_matches('"'), "utf-8" | "utf8" | "us-ascii"))
    {
        return Err(INVALID.into());
    }
    let bytes = bounded_body(response, MAX_DOCUMENT).await?;
    let body = String::from_utf8(bytes).map_err(|_| INVALID)?;
    let text = if kind == "text/html" { html_text(&body)? } else { body };
    if text.trim().is_empty() || text.contains('\0') {
        return Err("No readable document text was returned. Interactive sites aren't supported.".into());
    }
    Ok(text)
}

pub(crate) async fn run(spec: &OperationSpec) -> Result<(i32, String), String> {
    let document = validate(spec)?;
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let request = document.request().await.map_err(|_| "The public document address could not be verified.")?;
        let response = request
            .header(reqwest::header::ACCEPT, "text/plain, text/html, text/markdown")
            .send()
            .await
            .map_err(|_| "Could not retrieve this public document.")?;
        present(response).await.map(|text| (0, text))
    })
    .await
    .map_err(|_| "The document reader timed out.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::http;

    fn response(code: u16, kind: &str, body: impl Into<Vec<u8>>) -> Response {
        http::Response::builder().status(code).header("content-type", kind).body(body.into()).unwrap().into()
    }

    #[tokio::test]
    async fn reader_is_inert_bounded_and_reports_unusable_pages() {
        let html = r#"<!doctype html><HTML><head><title>Notes</title><style>CSS</style></head>
            <body>5 &amp; &#54; <a href="https://example.invalid">links</a>
            <script>window.open("HIDDEN")</script><form>FORM</form>
            <img src="nothing"><iframe>FRAME</iframe><p>Visible</p></body></HTML>"#;
        let text = present(response(200, "text/html; charset=UTF-8", html)).await.unwrap();
        assert_eq!(text, "Notes 5 & 6 links Visible");
        assert_eq!(present(response(200, "text/plain", "<b>literal</b>")).await.unwrap(), "<b>literal</b>");
        for bad in [
            response(302, "text/html", "<p>sign in</p>"),
            response(200, "application/javascript", "no"),
            response(200, "text/html", "<script>unfinished"),
            response(200, "text/html", "<p broken"),
            response(200, "text/plain; charset=utf-16", "unsupported"),
            response(200, "text/plain", vec![0xff, 0]),
            response(200, "text/plain", vec![b'a'; MAX_DOCUMENT + 1]),
            response(200, "text/plain", vec![b'a', 0, b'b']),
        ] {
            assert!(present(bad).await.is_err());
        }
    }

    #[test]
    fn reader_refuses_credentials_local_addresses_and_insecure_targets_before_dispatch() {
        let mut op = OperationSpec {
            tool: "document.read".into(),
            host: "owner".into(),
            cwd: String::new(),
            argv: vec![],
            plan: None,
        };
        for raw in [
            "http://example.com",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://192.168.2.10/",
            "file:///tmp/quote.txt",
            "https://user@example.com/",
            "https://example.com:8080/",
            "https://example.com/\n",
        ] {
            op.argv = vec![raw.into()];
            assert!(validate(&op).is_err(), "{raw}");
        }
        op.argv = vec!["https://docs.example.com/brief".into()];
        assert!(validate(&op).is_ok());
        op.argv.push("extra".into());
        assert!(validate(&op).is_err());
    }
}
