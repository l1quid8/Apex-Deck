//! Assistant conversation inference. Task execution stays in personal_worker.
use apex_core::work_steps::{StepKind, StepStatus, WorkStep};
use apex_core::{Backend, ParticipantConfig, Progress, Reply, TurnRequest};

/// A computer reply can wait on the user's app prompts and on slow apps.
const COMPUTER_LIMIT_SECONDS: u64 = 15 * 60;

/// What a reply did with its computer tools.
#[derive(Default)]
pub(crate) struct ComputerUse { pub used: bool, pub text_only: bool }

pub(crate) async fn reply(config: ParticipantConfig, request: TurnRequest, attachment_roots: Vec<std::path::PathBuf>) -> Result<(Reply, ComputerUse), String> {
    apex_adapters::assistant_profile_ok(&config)?;
    if let Backend::OpenAiCompatible { base_url, model, api_key_env } = &config.backend {
        if let Some(name)=api_key_env {
            if !apex_adapters::keys::present(name) { return Err("This assistant’s provider credential is missing on this machine. Connect it in Settings.".into()); }
        }
        if apex_adapters::api_model(base_url,api_key_env.as_deref(),model).await.is_some_and(|model|model.kind!=apex_adapters::ModelKind::Text) {
            return Err("Choose a text model for this assistant.".into());
        }
    }
    let computer=request.computer.is_some();
    let api = matches!(config.backend, Backend::OpenAiCompatible { .. });
    let limit=if computer {COMPUTER_LIMIT_SECONDS} else if api {120} else {300};
    let context=apex_adapters::BuildContext { path:crate::agents::login_path(), attachment_roots, ..Default::default() };
    let participant=if computer {apex_adapters::build_computer_assistant(config,&context)?} else {apex_adapters::build_assistant(config,&context)?};
    use std::sync::atomic::{AtomicBool,Ordering::Relaxed};
    let (used,text_only)=(AtomicBool::new(false),AtomicBool::new(false));
    let admin=request.admin.clone();
    // The tools-free API adapter has no tool progress. Report the actual
    // provider request so an ordinary API reply still has live and saved work.
    let report_api_request = |status| {
        if let Some(listener) = admin.as_ref().filter(|_| api && !computer) {
            listener.report(Progress::Work(&WorkStep {
                key: "assistant-model-request".into(),
                kind: StepKind::Other,
                label: "Generate reply".into(),
                detail: "Request a reply from the selected model.".into(),
                status,
                parent: None,
                folder: None,
                output: None,
                exit_code: None,
                duration_ms: None,
                output_cut: false,
            }));
        }
    };
    report_api_request(StepStatus::Running);
    let reply=tokio::time::timeout(std::time::Duration::from_secs(limit),participant.respond_with_progress(request,&|update| {
        // Ordinary progress does not imply the turn was given computer tools.
        if computer {
            if let apex_core::Progress::Work(step)=update {
                if step.kind!=apex_core::work_steps::StepKind::Thinking {used.store(true,Relaxed);}
                if step.key==crate::personal_worker::TEXT_ONLY_STEP {text_only.store(true,Relaxed);}
            }
        }
        if let Some(admin)=&admin {admin.report(update);}
    }))
        .await.map_err(|_|"The assistant provider timed out. You can retry or select another provider.".to_string())?
        .map_err(|error|error.to_string())?;
    if let Some(cut_off)=reply.cut_off { return Err(cut_off.error().into()); }
    report_api_request(StepStatus::Done);
    Ok((reply,ComputerUse{used:used.into_inner(),text_only:text_only.into_inner()}))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// An API profile whose every answer stops at the model's output limit.
    pub(crate) async fn cut_off_profile() -> ParticipantConfig {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0; 8192];
                // Read the whole request, so closing doesn't reset the reply.
                loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    bytes.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&bytes);
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let length = head.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap())
                    }).unwrap_or(0);
                    if n == 0 || body.len() >= length { break; }
                }
                let (status, body) = if bytes.starts_with(b"POST") {
                    ("200 OK", "data: {\"choices\":[{\"delta\":{\"content\":\"half\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n")
                } else {
                    ("404 Not Found", "")
                };
                socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        serde_json::from_value(serde_json::json!({"id":"cut","display_name":"Cut","backend":{
            "kind":"open_ai_compatible","base_url":format!("http://{address}/v1"),"model":"fixture-cut"
        }})).unwrap()
    }

    #[tokio::test]
    async fn a_cut_off_assistant_reply_is_an_error() {
        let result = reply(cut_off_profile().await, TurnRequest::default(), vec![]).await;
        assert_eq!(result.map(|(reply, _)| reply.text).unwrap_err(), apex_core::CutOff::Length.error());
    }
}
