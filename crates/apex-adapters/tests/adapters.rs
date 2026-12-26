use std::sync::Mutex;
use std::time::Duration;

use apex_adapters::{build, list_models, BuildContext, CliParticipant, OpenAiCompatParticipant};
use apex_core::{ActionKind, Approver, Decision, FileChange, ProposedAction};
use apex_core::{
    Access, Backend, Participant, ParticipantConfig, ParticipantError, ParticipantId, Role, Room,
    RoomOptions, Speaker, TurnPolicy, TurnRequest, ViewTurn,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn config(id: &str, backend: Backend) -> ParticipantConfig {
    ParticipantConfig {
        can_read_images: false,
        id: ParticipantId::new(id),
        display_name: id.to_string(),
        backend,
        persona: String::new(),
        access: Access::Read,
        effort: None,
        speed: None,
        voice: None,
        appearance: None, media: None
    }
}

fn request(text: &str) -> TurnRequest {
    TurnRequest {
        computer: None,
        effort_override: None,
        access: None,
        system: "You are a test bot.".into(),
        turns: vec![ViewTurn { role: Role::User, content: format!("[User]: {text}") }],
        unseen: vec![],
        plan: false,
        cwd: None,
        ..Default::default()
    }
}

/// The same request with the thread's Plan switch on, as the room sends it.
fn planning(text: &str) -> TurnRequest {
    TurnRequest { computer: None, effort_override: None, access: Some(Access::Read), plan: true, ..request(text) }
}

/// Run `respond` and return the result plus everything streamed.
async fn ask(
    participant: &dyn Participant,
    text: &str,
) -> (Result<apex_core::Reply, ParticipantError>, String) {
    let streamed = Mutex::new(String::new());
    let result =
        participant.respond(request(text), &|piece| streamed.lock().unwrap().push_str(piece)).await;
    (result, streamed.into_inner().unwrap())
}

// ---------------------------------------------------------------- CLI

#[cfg(unix)]
fn sh(script: &str) -> Backend {
    Backend::Cli { program: "sh".into(), args: vec!["-c".into(), script.into()] }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_reply_is_the_programs_output_and_is_streamed() {
    let bot = CliParticipant::new(config("cli", sh("printf 'hello '; printf 'from the tool\\n'")));
    let (result, streamed) = ask(&bot, "hi").await;
    assert_eq!(result.unwrap().text, "hello from the tool");
    assert_eq!(streamed, "hello from the tool\n");
}

#[cfg(unix)]
#[tokio::test]
async fn cli_receives_the_system_prompt_and_conversation_on_stdin() {
    let bot = CliParticipant::new(config("cli", sh("cat")));
    let mut turn = request("what is 2+2?");
    turn.notes = "\nUse the docs server.\n".into();
    let echoed = bot.respond(turn, &|_| {}).await.unwrap().text;
    assert!(echoed.contains("Use the docs server."));
    assert!(echoed.starts_with("You are a test bot."));
    assert!(echoed.contains("[User]: what is 2+2?"));
    assert!(echoed.ends_with("--- Your reply ---"));
}

#[cfg(unix)]
#[tokio::test]
async fn cli_failure_reports_the_exit_status_and_error_output() {
    let bot = CliParticipant::new(config("cli", sh("echo 'usage limit reached' >&2; exit 3")));
    let (result, _) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("usage limit reached"), "{message}");
            assert!(message.contains('3'), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_failure_with_pages_of_output_is_reduced_to_the_error() {
    // Shaped like a real agent failure: banner, echoed prompt, a huge log
    // line, then the line that matters.
    let script = r#"cat >/dev/null
echo "Some Agent v1.0" >&2
echo "user" >&2
echo "You are a test bot." >&2
head -c 40000 /dev/zero | tr '\0' 'x' >&2; echo >&2
echo 'ERROR: {"type":"error","status":400,"error":{"message":"The model is not supported."}}' >&2
exit 1"#;
    let bot = CliParticipant::new(config("cli", sh(script)));
    let (result, _) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.ends_with(": The model is not supported."), "{message}");
            assert!(message.len() < 200, "{}", message.len());
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_failure_explained_on_standard_output_is_reported() {
    // Claude Code prints a failure inside the run as its normal output and
    // leaves the error output empty.
    let bot = CliParticipant::new(config("cli", sh("cat >/dev/null; echo 'Not logged in · Please run /login'; exit 1")));
    let (result, _) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("Not logged in · Please run /login"), "{message}");
            assert!(!message.contains("no error output"), "{message}");
            assert!(message.contains("To fix:"), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[tokio::test]
async fn cli_missing_program_is_reported_as_not_configured() {
    let backend = Backend::Cli { program: "apex-deck-no-such-program".into(), args: vec![] };
    let bot = CliParticipant::new(config("cli", backend));
    let (result, _) = ask(&bot, "hi").await;
    assert!(matches!(result, Err(ParticipantError::NotConfigured(_))), "{result:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn cli_that_hangs_is_stopped_at_the_timeout() {
    let bot = CliParticipant::new(config("cli", sh("sleep 30")))
        .with_timeout(Duration::from_millis(200));
    let started = std::time::Instant::now();
    let (result, _) = ask(&bot, "hi").await;
    assert!(matches!(result, Err(ParticipantError::Failed(_))), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[cfg(unix)]
#[tokio::test]
async fn cli_timeout_terminates_the_process_tree_before_returning() {
    let dir = fake_tool("cli-tree-timeout", "unused", "");
    let pid_file = dir.join("descendant.pid");
    let script = format!("sleep 30 & echo $! > '{0}.tmp' && mv '{0}.tmp' '{0}' ; wait", pid_file.display());
    // Long enough for a busy CI machine to start the descendant and record
    // it before the timeout; 300 ms sometimes wasn't.
    let bot = CliParticipant::new(config("cli", sh(&script)))
        .with_timeout(Duration::from_millis(1500));
    let (result, _) = ask(&bot, "hi").await;
    assert!(matches!(result, Err(ParticipantError::Failed(_))), "{result:?}");
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let status = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        let state = String::from_utf8_lossy(&status.stdout);
        if state.trim().is_empty() || state.trim_start().starts_with('Z') { break; }
        assert!(std::time::Instant::now() < deadline, "descendant {pid} survived timeout (state {})", state.trim());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn timeout_reports_incomplete_cleanup_when_ownership_record_cannot_be_removed() {
    let dir = fake_tool("cli-cleanup-incomplete", "unused", "");
    let registry = dir.join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let pid_file = dir.join("descendant.pid");
    let script = format!("sleep 30 & echo $! > '{0}.tmp' && mv '{0}.tmp' '{0}' ; wait", pid_file.display());
    let bot = CliParticipant::new(config("cli", sh(&script)))
        .with_context(&BuildContext { process_registry: Some(registry.clone()), ..context_in(&dir) })
        .with_timeout(Duration::from_millis(500));

    let response = tokio::spawn(async move { ask(&bot, "hi").await.0 });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let manifest = loop {
        if let Some(path) = std::fs::read_dir(&registry).unwrap().flatten().map(|entry| entry.path()).find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json")) {
            break path;
        }
        assert!(std::time::Instant::now() < deadline, "worker ownership record was not created");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    std::fs::remove_file(&manifest).unwrap();
    std::fs::create_dir(&manifest).unwrap();

    let result = tokio::time::timeout(Duration::from_secs(4), response).await.unwrap().unwrap();
    assert!(matches!(result, Err(ParticipantError::CleanupIncomplete(_))), "{result:?}");
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    wait_for_process_to_stop(pid).await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn startup_recovery_kills_only_the_still_verified_owned_group() {
    struct GroupGuard(i32);
    impl Drop for GroupGuard {
        fn drop(&mut self) { unsafe { libc::kill(-self.0, libc::SIGKILL); } }
    }

    let dir = fake_tool("cli-registry-recovery", "unused", "");
    let registry = dir.join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let pid_file = dir.join("descendant.pid");
    let script = format!("sleep 30 & echo $! > '{0}.tmp' && mv '{0}.tmp' '{0}' ; wait", pid_file.display());
    let bot = std::sync::Arc::new(CliParticipant::new(config("cli", sh(&script)))
        .with_context(&BuildContext { process_registry: Some(registry.clone()), ..context_in(&dir) }));
    let worker = bot.clone();
    let response = tokio::spawn(async move { worker.respond(request("hi"), &|_| {}).await });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let manifest = loop {
        if let Some(path) = std::fs::read_dir(&registry).unwrap().flatten().map(|entry| entry.path()).find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json")) { break path; }
        assert!(std::time::Instant::now() < deadline, "worker ownership record was not created");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let group = record["pgid"].as_i64().unwrap() as i32;
    let _guard = GroupGuard(group);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !pid_file.exists() {
        assert!(std::time::Instant::now() < deadline, "fake worker did not start its descendant");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Model a daemon crash: preserve the child group and durable record while
    // intentionally forgetting the provider future that owns the direct child.
    std::mem::forget(response);
    apex_adapters::recover_owned_processes(&registry).unwrap();
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    wait_for_process_to_stop(pid).await;
    assert!(!manifest.exists(), "recovery removes the verified ownership record");
    drop(bot);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn stop_hook_terminates_and_reaps_the_process_tree_before_response_finishes() {
    let dir = fake_tool("cli-tree-stop", "unused", "");
    let pid_file = dir.join("descendant.pid");
    let script = format!("sleep 30 & echo $! > '{0}.tmp' && mv '{0}.tmp' '{0}' ; wait", pid_file.display());
    let bot = std::sync::Arc::new(CliParticipant::new(config("cli", sh(&script))).with_context(&context_in(&dir)));
    let participant = bot.clone();
    let response = tokio::spawn(async move { participant.respond(request("hi"), &|_| {}).await });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !pid_file.exists() {
        assert!(std::time::Instant::now() < deadline, "fake worker did not start its descendant");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(bot.cancel_active_turn().await.unwrap());
    let result = tokio::time::timeout(Duration::from_secs(1), response).await.unwrap().unwrap();
    assert!(result.is_err(), "cancelled CLI unexpectedly completed successfully: {result:?}");
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    let status = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
    let state = String::from_utf8_lossy(&status.stdout);
    assert!(state.trim().is_empty() || state.trim_start().starts_with('Z'), "descendant {pid} survived Stop (state {})", state.trim());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
async fn wait_for_process_to_stop(pid: i32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let status = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        let state = String::from_utf8_lossy(&status.stdout);
        if state.trim().is_empty() || state.trim_start().starts_with('Z') { break; }
        assert!(std::time::Instant::now() < deadline, "descendant {pid} survived cleanup (state {})", state.trim());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_that_keeps_printing_outlasts_the_timeout() {
    // Each line restarts the clock, so a turn longer than the limit is fine
    // as long as the tool never goes quiet for that long.
    // The gaps sit well under the limit so a slow CI runner can't trip it.
    let script = "for i in 1 2 3 4 5 6 7 8; do echo $i; sleep 0.2; done";
    let bot = CliParticipant::new(config("cli", sh(script))).with_timeout(Duration::from_millis(1000));
    let (result, _) = ask(&bot, "hi").await;
    assert!(result.is_ok(), "{result:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn cli_handles_a_prompt_larger_than_the_pipe_buffer() {
    // `cat` echoes while we are still writing; this would deadlock if the
    // prompt were written before reading began.
    let bot = CliParticipant::new(config("cli", sh("cat")));
    let big = "x".repeat(300_000);
    let (result, _) = ask(&bot, &big).await;
    assert!(result.unwrap().text.contains(&big));
}

#[cfg(unix)]
#[tokio::test]
async fn cli_runs_in_the_workspace_folder() {
    let dir = std::env::temp_dir().join(format!("apex-deck-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let real = std::fs::canonicalize(&dir).unwrap();
    let context = BuildContext { cwd: Some(dir.clone()), ..Default::default() };
    let bot = CliParticipant::new(config("cli", sh("cat >/dev/null; pwd -P"))).with_context(&context);
    let (result, _) = ask(&bot, "where are you?").await;
    assert_eq!(result.unwrap().text, real.to_string_lossy());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn cli_turn_runs_in_request_cwd() {
    let dir_context = std::env::temp_dir().join(format!("apex-cli-ctx-{}", std::process::id()));
    let dir_request = std::env::temp_dir().join(format!("apex-cli-req-{}", std::process::id()));
    std::fs::create_dir_all(&dir_context).unwrap();
    std::fs::create_dir_all(&dir_request).unwrap();
    let real_request = std::fs::canonicalize(&dir_request).unwrap();

    let context = BuildContext { cwd: Some(dir_context.clone()), ..BuildContext::default() };
    let bot = CliParticipant::new(config("cli", sh("cat >/dev/null; pwd -P"))).with_context(&context);
    let mut req = request("where are you?");
    req.cwd = Some(dir_request.clone());

    let result = bot.respond(req, &|_| {}).await;
    assert_eq!(result.unwrap().text, real_request.to_string_lossy());

    let _ = std::fs::remove_dir_all(&dir_context);
    let _ = std::fs::remove_dir_all(&dir_request);
}

#[cfg(unix)]
#[tokio::test]
async fn cli_gets_the_threads_temp_folder_as_tmpdir() {
    let dir = std::env::temp_dir().join(format!("apex-deck-tmp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let context = BuildContext { temp: Some(dir.clone()), ..Default::default() };
    let bot = CliParticipant::new(config("cli", sh("cat >/dev/null; printf %s \"$TMPDIR\""))).with_context(&context);
    let (result, _) = ask(&bot, "where is scratch?").await;
    assert_eq!(result.unwrap().text, dir.to_string_lossy());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn cli_reports_a_workspace_folder_that_no_longer_exists() {
    let context = BuildContext { cwd: Some("/no/such/apex-deck/folder".into()), ..Default::default() };
    let bot = CliParticipant::new(config("cli", sh("echo hi"))).with_context(&context);
    let (result, _) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("workspace folder"), "{message}");
            assert!(message.contains("/no/such/apex-deck/folder"), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_finds_the_program_on_the_path_it_is_given() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("apex-deck-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join("apex-deck-test-tool");
    std::fs::write(&tool, "#!/bin/sh\ncat >/dev/null\necho found-on-custom-path\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

    let backend = Backend::Cli { program: "apex-deck-test-tool".into(), args: vec![] };
    // Not on the app's own PATH.
    let (missing, _) = ask(&CliParticipant::new(config("cli", backend.clone())), "hi").await;
    assert!(matches!(missing, Err(ParticipantError::NotConfigured(_))), "{missing:?}");

    let path = format!("{}:/usr/bin:/bin", dir.to_string_lossy());
    let context = BuildContext { path: Some(path), ..Default::default() };
    let bot = CliParticipant::new(config("cli", backend)).with_context(&context);
    let (found, _) = ask(&bot, "hi").await;
    assert_eq!(found.unwrap().text, "found-on-custom-path");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn cli_colour_codes_are_removed_from_the_reply_and_the_stream() {
    let bot = CliParticipant::new(config("cli", sh("cat >/dev/null; printf '\\033[1;32mgreen\\033[0m text'")));
    let (result, streamed) = ask(&bot, "hi").await;
    assert_eq!(result.unwrap().text, "green text");
    assert_eq!(streamed, "green text");
}

/// A stand-in for a real agent: a script named like the tool that prints
/// the arguments it was started with. This checks that an `Agent` backend
/// runs the command the preset builds, in the workspace, with the prompt
/// on standard input.
#[cfg(unix)]
#[tokio::test]
async fn codex_agent_refuses_exec_even_when_model_effort_and_access_are_configured() {
    use apex_core::AgentTool;
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("apex-deck-agent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join("codex");
    std::fs::write(
        &tool,
        "#!/bin/sh\n[ \"$1\" = app-server ] && exit 2\nprintf 'args:%s ' \"$@\"\nprintf 'stdin-bytes:'\nwc -c | tr -d ' '\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: Some("some-model".into()) });
    cfg.access = Access::Edits;
    cfg.effort = Some("high".into());
    let context = BuildContext { cwd: Some(dir.clone()), path: Some(format!("{}:/usr/bin:/bin", dir.to_string_lossy())), ..Default::default() };
    let bot = build(cfg, &context);
    let (result, _) = ask(bot.as_ref(), "hey, testing").await;
    assert!(result.unwrap_err().to_string().contains("MCP approvals require it"));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------- HTTP

/// A one-shot HTTP server. It answers the first request with `status` and
/// the given body pieces (sent as separate writes) and returns what it was
/// sent.
async fn serve_once(
    status: &'static str,
    pieces: Vec<&'static [u8]>,
) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        // Nothing else is served: the bot's model lookup is refused at once.
        drop(listener);
        let mut received = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let read = socket.read(&mut buffer).await.unwrap();
            received.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&received).into_owned();
            if let Some(split) = text.find("\r\n\r\n") {
                let length = text[..split]
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if received.len() >= split + 4 + length {
                    break;
                }
            }
            if read == 0 {
                break;
            }
        }
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        for piece in pieces {
            socket.write_all(piece).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        socket.shutdown().await.unwrap();
        String::from_utf8_lossy(&received).into_owned()
    });
    (address, handle)
}

fn api(base_url: String, api_key_env: Option<&str>) -> Backend {
    Backend::OpenAiCompatible {
        base_url,
        model: "test-model".into(),
        api_key_env: api_key_env.map(str::to_string),
    }
}

#[tokio::test]
async fn api_streams_text_even_when_events_are_split_mid_line_and_mid_character() {
    // "café" with the two bytes of 'é' in different writes, and one event
    // cut in the middle of its JSON.
    let (address, server) = serve_once(
        "200 OK",
        vec![
            b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"con",
            b"tent\":\"The caf\xc3",
            b"\xa9 is \"}}]}\n\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"open.\"}}]}\n\n",
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":21,\"completion_tokens\":5}}\n\ndata: [DONE]\n\n",
        ],
    )
    .await;

    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let (result, streamed) = ask(&bot, "is it open?").await;
    let reply = result.unwrap();

    assert_eq!(reply.text, "The café is open.");
    assert_eq!(streamed, "The café is open.");
    assert_eq!(reply.input_tokens, Some(21));
    assert_eq!(reply.output_tokens, Some(5));

    let sent = server.await.unwrap();
    assert!(sent.starts_with("POST /chat/completions "), "{sent}");
    let body: serde_json::Value =
        serde_json::from_str(sent.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][0]["content"], "You are a test bot.");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["messages"][1]["content"], "[User]: is it open?");
    assert!(!sent.to_ascii_lowercase().contains("authorization:"));
}

#[tokio::test]
async fn api_sends_the_key_from_the_named_environment_variable() {
    let (address, server) =
        serve_once("200 OK", vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n"]).await;
    std::env::set_var("APEX_DECK_TEST_KEY", "sk-test-123");

    let bot = OpenAiCompatParticipant::new(config("api", api(address, Some("APEX_DECK_TEST_KEY"))));
    let (result, _) = ask(&bot, "hi").await;
    assert_eq!(result.unwrap().text, "ok");

    let sent = server.await.unwrap().to_ascii_lowercase();
    assert!(sent.contains("authorization: bearer sk-test-123"), "{sent}");
}

#[tokio::test]
async fn api_missing_key_is_not_configured_and_sends_nothing() {
    let bot = OpenAiCompatParticipant::new(config(
        "api",
        api("http://127.0.0.1:9".into(), Some("APEX_DECK_KEY_THAT_IS_NOT_SET")),
    ));
    let (result, _) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::NotConfigured(message)) => {
            assert!(message.contains("APEX_DECK_KEY_THAT_IS_NOT_SET"))
        }
        other => panic!("expected not configured, got {other:?}"),
    }
}

#[tokio::test]
async fn api_error_status_is_reported_with_the_servers_message() {
    let (address, _server) =
        serve_once("429 Too Many Requests", vec![b"{\"error\":{\"message\":\"slow down\"}}"]).await;
    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let (result, streamed) = ask(&bot, "hi").await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("429"), "{message}");
            assert!(message.contains("slow down"), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
    assert_eq!(streamed, "");
}

#[tokio::test]
async fn api_stream_that_ends_without_done_still_returns_what_arrived() {
    let (address, _server) =
        serve_once("200 OK", vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}"]).await;
    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let (result, _) = ask(&bot, "hi").await;
    assert_eq!(result.unwrap().text, "partial");
}

#[tokio::test]
async fn model_list_is_read_from_the_models_endpoint_and_sorted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = [0u8; 4096];
        let read = socket.read(&mut buffer).await.unwrap();
        let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let body = r#"{"object":"list","data":[{"id":"qwen:7b"},{"id":"llama3"},{"id":"llama3"},{"object":"model"}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
        request
    });

    let models = list_models(&format!("{address}/"), None).await.unwrap();
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["llama3", "qwen:7b"]);
    assert!(server.await.unwrap().starts_with("GET /v1/models "));
}

#[tokio::test]
async fn api_reply_reports_context_fill_and_the_servers_cost() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buffer = [0u8; 16384];
                let read = socket.read(&mut buffer).await.unwrap();
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let (kind, body) = if request.starts_with("GET /v1/models ") {
                    ("application/json", r#"{"data":[{"id":"test-model","context_length":1000,"model_spec":{"name":"Test","pricing":{"input":{"usd":1.0},"output":{"usd":2.0}}}}]}"#)
                } else {
                    ("text/event-stream", "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":200,\"completion_tokens\":50},\"cost\":{\"usd\":0.0005}}\n\ndata: [DONE]\n\n")
                };
                let response = format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.shutdown().await.unwrap();
            });
        }
    });

    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let context = std::sync::Mutex::new(None);
    let reply = bot
        .respond_with_progress(request("hi"), &|update| {
            if let apex_core::Progress::Context(fill) = update {
                *context.lock().unwrap() = Some((fill.used_tokens, fill.window_tokens));
            }
        })
        .await
        .unwrap();

    assert_eq!(reply.text, "Hi");
    assert_eq!(reply.cost_micros, Some(500));
    assert_eq!(*context.lock().unwrap(), Some((250, 1000)));
}

#[tokio::test]
async fn api_reported_context_takes_precedence_over_model_metadata_estimate() {
    use apex_core::{ContextUse, Progress};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 16384];
            let read = socket.read(&mut buffer).await.unwrap();
            let incoming = String::from_utf8_lossy(&buffer[..read]);
            let (kind, body) = if incoming.starts_with("GET /v1/models ") {
                ("application/json", r#"{"data":[{"id":"test-model","context_length":1000000}]}"#)
            } else {
                ("text/event-stream", "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":4,\"context\":{\"used_tokens\":12345,\"window_tokens\":200000,\"estimated\":false}}}\n\ndata: [DONE]\n\n")
            };
            let response = format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let contexts = Mutex::new(Vec::new());
    let reply = bot.respond_with_progress(request("hi"), &|update| {
        if let Progress::Context(fill) = update {
            contexts.lock().unwrap().push(fill);
        }
    }).await.unwrap();
    server.await.unwrap();

    assert_eq!(reply.text, "Hi");
    assert_eq!(*contexts.lock().unwrap(), vec![ContextUse {
        used_tokens: 12345,
        window_tokens: 200000,
        estimated: false,
    }], "reported context must not be replaced by a token-count estimate");
}

/// A real `deepseek-chat` turn captured through this adapter on 2026-10-22
/// (see `probe-notes-all-providers.md`): round one is the model calling
/// `todo_write` with four steps, round two is its reply after Deck ran the
/// tool. Replaying the raw SSE keeps the whole path covered without a key.
const DEEPSEEK_TODO_CALL: &[u8] =
    include_bytes!("fixtures/work_steps/deepseek_todo_write.1.sse");
const DEEPSEEK_AFTER_TOOL: &[u8] =
    include_bytes!("fixtures/work_steps/deepseek_todo_write.2.sse");

/// Read one HTTP request: headers, then the body its `content-length` names.
async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = socket.read(&mut chunk).await.unwrap();
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&buffer);
        if let Some(split) = text.find("\r\n\r\n") {
            let length = text[..split]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|value| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if buffer.len() >= split + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

#[tokio::test]
async fn deepseek_todo_write_becomes_the_bots_todo_list() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut chats: Vec<String> = Vec::new();
        for _ in 0..4 {
            let Ok(Ok((mut socket, _))) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await else { break };
            let request = read_http_request(&mut socket).await;
            let (kind, body): (&str, &[u8]) = if request.starts_with("GET ") {
                ("application/json", br#"{"data":[{"id":"test-model"}]}"#)
            } else if chats.is_empty() {
                chats.push(request);
                ("text/event-stream", DEEPSEEK_TODO_CALL)
            } else {
                chats.push(request);
                ("text/event-stream", DEEPSEEK_AFTER_TOOL)
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
            socket.shutdown().await.unwrap();
        }
        chats
    });

    // `build` gives the bot its tool box; a bare participant would send no
    // tools and the captured call would never run.
    let context = BuildContext {
        cwd: Some(std::env::temp_dir()),
        ..Default::default()
    };
    let bot = build(config("deepseek", api(address, None)), &context);
    let lists = std::sync::Mutex::new(Vec::new());
    let reply = bot
        .respond_with_progress(request("set up a plan to move SQLite to Postgres"), &|update| {
            if let apex_core::Progress::Todo(items) = update {
                lists.lock().unwrap().push(items.to_vec());
            }
        })
        .await
        .unwrap();

    let seen = lists.into_inner().unwrap();
    let list = seen.last().expect("the model's todo_write should surface as a list");
    assert_eq!(list.len(), 4, "{list:?}");
    assert_eq!(list[0].status, apex_core::work_steps::TodoStatus::InProgress, "{list:?}");
    assert_eq!(list[1].status, apex_core::work_steps::TodoStatus::Pending, "{list:?}");
    assert!(!reply.text.is_empty());

    // Deck ran the tool before asking again: the second request carries the
    // tool result, not just the model's arguments.
    let chats = server.await.unwrap();
    assert!(chats[1].contains(r#""role":"tool""#), "{}", &chats[1][..200.min(chats[1].len())]);
    assert!(chats[1].contains("The to-do list has 4 items."), "{}", &chats[1][..400.min(chats[1].len())]);
}

#[tokio::test]
async fn model_list_reports_a_server_that_is_not_running() {
    // Port 9 (discard) is not listening on a normal machine.
    let error = list_models("http://127.0.0.1:9/v1", None).await.unwrap_err();
    assert!(error.contains("could not reach"), "{error}");
}

// ---------------------------------------------------------------- mixed room

#[cfg(unix)]
#[tokio::test]
async fn one_room_can_mix_an_api_bot_a_cli_bot_and_a_scripted_bot() {
    let (address, _server) = serve_once(
        "200 OK",
        vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"api says hi\"}}]}\n\ndata: [DONE]\n\n"],
    )
    .await;

    let roster = vec![
        build(config("api", api(address, None)), &BuildContext::default()),
        build(config("cli", sh("printf 'cli says hi'")), &BuildContext::default()),
        build(config("fake", Backend::Scripted { lines: vec!["fake says hi".into()] }), &BuildContext::default()),
    ];
    let mut room = Room::new(roster, RoomOptions { policy: TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
    room.post_human("roll call", &|_| {}).await;

    let said: Vec<(String, String)> = room
        .transcript()
        .iter()
        .map(|m| {
            let who = match &m.speaker {
                Speaker::Human => "human".to_string(),
                Speaker::Bot(id) => id.to_string(),
            };
            (who, m.text.clone())
        })
        .collect();
    assert_eq!(
        said,
        [
            ("human".to_string(), "roll call".to_string()),
            ("api".to_string(), "api says hi".to_string()),
            ("cli".to_string(), "cli says hi".to_string()),
            ("fake".to_string(), "fake says hi".to_string()),
        ]
    );
}

/// Put an executable called `name` in a fresh folder and return the folder.
#[cfg(unix)]
fn fake_tool(tag: &str, name: &str, script: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("apex-deck-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join(name);
    std::fs::write(&tool, script).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

#[cfg(unix)]
fn context_in(dir: &std::path::Path) -> BuildContext {
    BuildContext { cwd: Some(dir.to_path_buf()), path: Some(format!("{}:/usr/bin:/bin", dir.to_string_lossy())), attachment_roots: vec![dir.to_path_buf()], ..Default::default() }
}

/// A thread can be opened while the machine is too busy to read the terminal's PATH.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_made_before_the_path_was_known_finds_its_tool_once_it_is() {
    static KNOWN: Mutex<Option<String>> = Mutex::new(None);
    let dir = fake_tool("late-path", "apex-late-tool", "#!/bin/sh\nprintf found");
    let context = BuildContext { path: None, find_path: Some(|| KNOWN.lock().unwrap().clone()), ..context_in(&dir) };
    let bot = build(config("late", Backend::Cli { program: "apex-late-tool".into(), args: vec![] }), &context);
    let (before, _) = ask(&*bot, "hi").await;
    assert!(matches!(before, Err(ParticipantError::NotConfigured(_))), "{before:?}");
    *KNOWN.lock().unwrap() = context_in(&dir).path;
    let (after, _) = ask(&*bot, "hi").await;
    assert_eq!(after.unwrap().text, "found");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Run one turn the way the room does and collect text and activity.
async fn work(
    participant: &dyn Participant,
) -> (Result<apex_core::Reply, ParticipantError>, String, Vec<String>) {
    use apex_core::Progress;
    let text = Mutex::new(String::new());
    let activity = Mutex::new(Vec::new());
    let result = participant
        .respond_with_progress(request("hi"), &|update| match update {
            Progress::Text(piece) => text.lock().unwrap().push_str(piece),
            Progress::Activity(line) => activity.lock().unwrap().push(line.to_string()),
            _ => {}
        })
        .await;
    (result, text.into_inner().unwrap(), activity.into_inner().unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn claude_code_events_become_streamed_text_activity_and_token_counts() {
    use apex_core::AgentTool;
    let script = r#"#!/bin/sh
IFS= read -r prompt
cat <<JSONL
{"type":"system","subtype":"init"}
{"type":"stream_event","event":{"type":"message_start"},"parent_tool_use_id":null}
{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"$PWD/notes.txt"}}]},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"message_start"},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"It says "}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello."}},"parent_tool_use_id":null}
{"type":"assistant","message":{"content":[{"type":"text","text":"It says hello."}]},"parent_tool_use_id":null}
{"type":"result","subtype":"success","is_error":false,"result":"It says hello.","usage":{"input_tokens":5,"cache_read_input_tokens":95,"output_tokens":9}}
JSONL
"#;
    let dir = fake_tool("claude-events", "claude", script);
    let cfg = config("opus", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    let bot = build(cfg, &context_in(&dir));

    let (result, text, activity) = work(bot.as_ref()).await;
    let reply = result.unwrap();
    assert_eq!(reply.text, "It says hello.");
    assert_eq!((reply.input_tokens, reply.output_tokens), (Some(100), Some(9)));
    assert_eq!(text, "It says hello.");
    assert_eq!(activity, ["Reading notes.txt"]);

    // The plain `respond` entry point gets the same text and no activity.
    let (result, streamed) = ask(bot.as_ref(), "hi").await;
    assert_eq!(result.unwrap().text, "It says hello.");
    assert_eq!(streamed, "It says hello.");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn claude_code_failure_inside_the_run_is_reported_from_its_result_event() {
    use apex_core::AgentTool;
    let script = r#"#!/bin/sh
IFS= read -r prompt
echo '"m" is not in the model catalog' >&2
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Not logged in · Please run /login"}]}}'
echo '{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}'
exit 1
"#;
    let dir = fake_tool("claude-fails", "claude", script);
    let cfg = config("opus", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    let (result, _, _) = work(build(cfg, &context_in(&dir)).as_ref()).await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("Not logged in · Please run /login"), "{message}");
            assert!(!message.contains("model catalog"), "{message}");
            assert!(message.contains("To fix:"), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn without_an_app_server_codex_does_not_run_ungated_exec() {
    use apex_core::AgentTool;
    let script = r#"#!/bin/sh
[ "$1" = app-server ] && exit 2
cat >/dev/null
case "$*" in
*"--model broken"*)
  echo '{"type":"error","message":"Reconnecting... 5/5 (unexpected status 401 Unauthorized)"}'
  echo '{"type":"turn.failed","error":{"message":"unexpected status 401 Unauthorized: Missing bearer"}}'
  exit 1;;
esac
echo '{"type":"thread.started","thread_id":"t"}'
echo '{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"ls","aggregated_output":"","exit_code":null,"status":"in_progress"}}'
echo '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Two files here."}}'
echo '{"type":"turn.completed","usage":{"input_tokens":50,"cached_input_tokens":10,"output_tokens":6,"reasoning_output_tokens":0}}'
"#;
    let dir = fake_tool("codex-events", "codex", script);
    let context = context_in(&dir);

    let good = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context);
    let (result, text, activity) = work(good.as_ref()).await;
    assert!(result.unwrap_err().to_string().contains("MCP approvals require it"));
    assert!(text.is_empty());
    assert!(activity.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for `codex app-server`: answers the three requests a turn
/// makes and then reports the turn the way the real server does.
#[cfg(unix)]
const FAKE_CODEX_SERVER: &str = r#"#!/bin/sh
if [ "$1" != app-server ]; then
  cat >/dev/null
  echo '{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"from exec"}}'
  exit 0
fi
while IFS= read -r line; do
  case "$line" in
  *'"mcpServerStatus/list"'*) echo '{"id":10,"result":{"data":[],"nextCursor":null}}' ;;
 *'"plugin/list"'*) echo '{"id":110,"result":{"marketplaces":[]}}' ;;
  *'"initialize"'*) echo '{"id":0,"result":{"userAgent":"fake"}}' ;;
  *'"thread/start"'*)
    case "$line" in *'"model":"no-server"'*) echo '{"id":1,"error":{"code":-32600,"message":"threads are switched off"}}'; continue ;; esac
    echo '{"method":"remoteControl/status/changed","params":{"status":"disabled"}}'
    echo '{"id":1,"result":{"thread":{"id":"thread-1"}}}' ;;
  *'"turn/start"'*)
    echo '{"id":2,"result":{"turn":{"id":"turn-1","status":"inProgress"}}}'
    case "$line" in *'"effort":"high"'*) effort=high ;; *) effort=default ;; esac
    case "$line" in
    *'please fail'*)
      echo '{"method":"error","params":{"error":{"message":"Reconnecting... 2/5","additionalDetails":"401"},"willRetry":true}}'
      echo '{"method":"turn/completed","params":{"turn":{"status":"failed","error":{"message":"unexpected status 401 Unauthorized: Missing bearer"}}}}' ;;
    *)
      echo '{"method":"item/started","params":{"item":{"type":"commandExecution","id":"i1","command":"ls -la","status":"inProgress"}}}'
      echo '{"id":"ask-1","method":"item/commandExecution/requestApproval","params":{"itemId":"i1"}}'
      IFS= read -r answer
      case "$answer" in *'"decline"'*) refused=yes ;; *'"accept"'*) refused=no ;; *) refused=unanswered ;; esac
      echo '{"method":"item/agentMessage/delta","params":{"itemId":"i2","delta":"Two files"}}'
      echo '{"method":"item/agentMessage/delta","params":{"itemId":"i2","delta":" here."}}'
      echo "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"agentMessage\",\"id\":\"i2\",\"text\":\"Two files here. effort=$effort refused=$refused\"}}}"
      echo '{"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"total":{"inputTokens":50,"outputTokens":6}}}}'
      echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
    esac ;;
  esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn codex_app_server_streams_the_reply_in_pieces_and_declines_when_nobody_can_be_asked() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-server", "codex", FAKE_CODEX_SERVER);
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: Some("some-model".into()) });
    cfg.effort = Some("high".into());
    let bot = build(cfg, &context_in(&dir));

    let (result, text, activity) = work(bot.as_ref()).await;
    let reply = result.unwrap();
    // The streamed pieces are what was shown; the reply is the whole message.
    assert_eq!(text, "Two files here.");
    assert_eq!(reply.text, "Two files here. effort=high refused=yes");
    assert_eq!((reply.input_tokens, reply.output_tokens), (Some(50), Some(6)));
    assert_eq!(activity, ["Checking MCP tool approval policies", "Listing files", "Waiting for approval: Run a command"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for `codex app-server` that refuses the MCP inventory unless
/// `plugin/list` was already sent, and answers the plugins only after the
/// inventory, the way a slower request can finish second.
#[cfg(unix)]
const FAKE_CODEX_PLUGINS: &str = r#"#!/bin/sh
while IFS= read -r line; do
 case "$line" in
 *'"method":"initialize"'*) echo '{"id":0,"result":{}}' ;;
 *'"plugin/list"'*) asked=yes ;;
 *'"mcpServerStatus/list"'*)
  [ -n "$asked" ] || { echo '{"id":10,"error":{"message":"plugins were not asked alongside the inventory"}}'; continue; }
  echo '{"id":10,"result":{"data":[{"name":"probe","tools":{}}],"nextCursor":null}}'
  echo 'PLUGINS_ANSWER' ;;
 *'"thread/start"'*) echo '{"id":1,"result":{"thread":{"id":"thread-plugins"}}}' ;;
 *'"turn/start"'*)
  echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"r","text":"done"}}}'
  echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
 *'"account/rateLimits/read"'*) echo '{"id":3,"result":{}}' ;;
 esac
done
"#;

/// Run one turn and collect its activity and the tool server lists it reported.
async fn work_with_servers(participant: &dyn Participant) -> (Result<apex_core::Reply, ParticipantError>, Vec<String>, Vec<Vec<apex_core::server_request::ToolServer>>) {
    use apex_core::Progress;
    let activity = Mutex::new(Vec::new());
    let servers = Mutex::new(Vec::new());
    let result = participant
        .respond_with_progress(request("hi"), &|update| match update {
            Progress::Activity(line) => activity.lock().unwrap().push(line.to_string()),
            Progress::ToolServers(names) => servers.lock().unwrap().push(names.to_vec()),
            _ => {}
        })
        .await;
    (result, activity.into_inner().unwrap(), servers.into_inner().unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn codex_lists_plugins_alongside_the_mcp_inventory_for_the_menu() {
    use apex_core::AgentTool;
    let plugins = r#"{"id":110,"result":{"marketplaces":[{"plugins":[{"name":"design","installed":true,"enabled":true}]}]}}"#;
    let dir = fake_tool("codex-plugins", "codex", &FAKE_CODEX_PLUGINS.replace("PLUGINS_ANSWER", plugins));
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
    let (result, activity, servers) = work_with_servers(bot.as_ref()).await;
    assert_eq!(result.unwrap().text, "done");
    assert_eq!(servers.iter().map(|list| list.iter().map(|entry| entry.token.as_str()).collect::<Vec<_>>()).collect::<Vec<_>>(), [["design", "probe"]]);
    assert_eq!(activity, ["Checking MCP tool approval policies"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_turn_runs_when_the_plugin_list_fails_and_leaves_the_menu_alone() {
    use apex_core::AgentTool;
    let plugins = r#"{"id":110,"error":{"code":-32603,"message":"marketplace unavailable"}}"#;
    let dir = fake_tool("codex-plugins-fail", "codex", &FAKE_CODEX_PLUGINS.replace("PLUGINS_ANSWER", plugins));
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
    let (result, _, servers) = work_with_servers(bot.as_ref()).await;
    assert_eq!(result.unwrap().text, "done");
    assert!(servers.is_empty(), "a partial list would hide plugin names: {servers:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Run one turn against a fake `claude` or `codex` that saves the
/// environment it was started with and the prompt it was sent. Returns
/// `(environment, prompt)`.
#[cfg(unix)]
async fn phone_probe(tool: apex_core::AgentTool, phone: Option<apex_adapters::DeckEnv>) -> (String, String) {
    let (name, script) = match tool {
        apex_core::AgentTool::ClaudeCode => ("claude", r#"#!/bin/sh
env > "$PWD/env.txt"
IFS= read -r prompt
printf '%s\n' "$prompt" > "$PWD/prompt.txt"
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
"#.to_string()),
        _ => ("codex", FAKE_CODEX_SERVER
            .replace("#!/bin/sh\n", "#!/bin/sh\nenv > \"$PWD/env.txt\"\n")
            .replace("  *'\"turn/start\"'*)\n", "  *'\"turn/start\"'*)\n    printf '%s\\n' \"$line\" > \"$PWD/prompt.txt\"\n")),
    };
    let script = script.replace("env > \"$PWD/env.txt\"", "env > \"$PWD/env.txt\"\nprintf 'arg:%s\\n' \"$@\" >> \"$PWD/env.txt\"");
    let dir = fake_tool(&format!("phone-probe-{name}-{}", phone.is_some()), name, &script);
    let mut cfg = config("jig", Backend::Agent { tool, model: None });
    cfg.access = Access::Full;
    cfg.display_name = "Jigga".into();
    let bot = build(cfg, &BuildContext { deck: phone, ..context_in(&dir) });
    let (result, _, _) = work(bot.as_ref()).await;
    result.unwrap();
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap();
    let seen = (read("env.txt"), read("prompt.txt"));
    std::fs::remove_dir_all(&dir).unwrap();
    seen
}

#[cfg(unix)]
#[tokio::test]
async fn claude_and_codex_processes_get_the_phone_variables_and_the_hint() {
    use apex_core::AgentTool;
    let phone = || Some(apex_adapters::DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room-9".into(), simulator: true });
    let names = ["APEX_DECK_BIN", "APEX_DECK_PHONE_SOCKET", "APEX_DECK_ROOM", "APEX_DECK_BOT", "APEX_DECK_BOT_NAME"];
    for tool in [AgentTool::ClaudeCode, AgentTool::Codex] {
        let (env, prompt) = phone_probe(tool, phone()).await;
        for line in ["APEX_DECK_BIN=/A/apex-daemon", "APEX_DECK_PHONE_SOCKET=/D/daemon.sock", "APEX_DECK_ROOM=room-9", "APEX_DECK_BOT=jig", "APEX_DECK_BOT_NAME=Jigga"] {
            assert!(env.lines().any(|seen| seen == line), "{tool:?} did not get {line}: {env}");
        }
        assert!(prompt.contains("Deck's Phone tab") && prompt.contains("phone help"), "{tool:?} prompt had no hint: {prompt}");
        if tool == AgentTool::Codex {
            assert!(env.lines().any(|seen| seen == "arg:shell_environment_policy.set.APEX_DECK_BIN=\"/A/apex-daemon\""), "Codex shells would lose their phone variables: {env}");
        }

        let (env, prompt) = phone_probe(tool, None).await;
        // Other tests in this file set unrelated APEX_DECK_* variables, so
        // look for the five phone names only. When these tests run inside a
        // Deck chat, the test itself already has the five set; a child that
        // inherits those unchanged did not get them from the bot.
        let inherited = |seen: &str| names.iter().any(|name| std::env::var(name).is_ok_and(|value| seen == format!("{name}={value}")));
        let leaked = |seen: &str| names.iter().any(|name| seen.starts_with(&format!("{name}="))) && !inherited(seen);
        assert!(!env.lines().any(leaked), "{tool:?} got phone variables with the phone off: {env}");
        assert!(!prompt.contains("Phone tab"), "{tool:?} got the hint with the phone off: {prompt}");
        assert!(!env.contains("shell_environment_policy.set.APEX_DECK_"));
    }
}

/// A custom command at Full gets Deck's command line and the delegation
/// and `task run` lines; the same bot built tool-free gets none of it.
#[cfg(unix)]
#[tokio::test]
async fn custom_commands_get_the_deck_command_line_at_full_and_none_tool_free() {
    let dir = fake_tool("deck-custom", "custom-agent", "#!/bin/sh\nenv > \"$PWD/env.txt\"\ncat > \"$PWD/prompt.txt\"\necho ok\n");
    let deck = Some(apex_adapters::DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room-7".into(), simulator: false });
    let mut cfg = config("custom", Backend::Cli { program: "custom-agent".into(), args: vec![] });
    cfg.access = Access::Full;
    let context = BuildContext { deck: deck.clone(), ..context_in(&dir) };
    let mut turn = request("hi");
    turn.delegation_turn = Some("turn-7".into());
    turn.command_turn = Some("cmd-7".into());
    build(cfg.clone(), &context).respond(turn.clone(), &|_| {}).await.unwrap();
    let env = std::fs::read_to_string(dir.join("env.txt")).unwrap();
    for line in ["APEX_DECK_BIN=/A/apex-daemon", "APEX_DECK_PHONE_SOCKET=/D/daemon.sock", "APEX_DECK_ROOM=room-7", "APEX_DECK_BOT=custom"] {
        assert!(env.lines().any(|seen| seen == line), "missing {line}: {env}");
    }
    let prompt = std::fs::read_to_string(dir.join("prompt.txt")).unwrap();
    assert!(prompt.contains("task delegate --turn turn-7") && prompt.contains("task run --turn cmd-7"), "{prompt}");

    std::fs::remove_file(dir.join("env.txt")).unwrap();
    let tool_free = apex_adapters::CliParticipant::new(cfg).with_context(&context).with_computer_tools_only();
    let _ = tool_free.respond(turn, &|_| {}).await;
    if let Ok(env) = std::fs::read_to_string(dir.join("env.txt")) {
        let leaked = |seen: &&str| seen.starts_with("APEX_DECK_") && !std::env::var(seen.split('=').next().unwrap()).is_ok_and(|v| seen.ends_with(&v));
        assert!(!env.lines().any(|line| leaked(&line)), "a tool-free custom command got Deck variables: {env}");
        let prompt = std::fs::read_to_string(dir.join("prompt.txt")).unwrap();
        assert!(!prompt.contains("task delegate") && !prompt.contains("task run --turn"), "{prompt}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_app_server_failed_turn_is_reported_and_not_retried_another_way() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-server-fails", "codex", FAKE_CODEX_SERVER);
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
    let streamed = Mutex::new(String::new());
    let result = bot
        .respond(
            TurnRequest {
                computer: None,
                effort_override: None,
                access: None,
                system: "You are a test bot.".into(),
                turns: vec![ViewTurn { role: Role::User, content: "[User]: please fail".into() }],
                unseen: vec![],
                plan: false,
                cwd: None,
                ..Default::default()
            },
            &|piece| streamed.lock().unwrap().push_str(piece),
        )
        .await;
    match result {
        Err(ParticipantError::Failed(message)) => {
            assert!(message.contains("401 Unauthorized: Missing bearer"), "{message}");
            assert!(message.contains("codex login"), "{message}");
            assert!(!message.contains("from exec"), "{message}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_refuses_ungated_exec_when_the_app_server_cannot_start_a_thread() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-server-off", "codex", FAKE_CODEX_SERVER);
    let cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: Some("no-server".into()) });
    let (result, text, _) = work(build(cfg, &context_in(&dir)).as_ref()).await;
    assert!(result.unwrap_err().to_string().contains("MCP approvals require it"));
    assert!(text.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Answers every proposal the same way and keeps what was proposed.
struct Fixed {
    answer: Decision,
    asked: Mutex<Vec<ProposedAction>>,
    /// What the person says to a question; nothing means they skip it.
    said: Mutex<Option<apex_core::Answer>>,
    questions: Mutex<Vec<apex_core::Question>>,
}

impl Fixed {
    fn new(answer: Decision) -> Self {
        Self { answer, asked: Mutex::new(Vec::new()), said: Mutex::new(None), questions: Mutex::new(Vec::new()) }
    }
}

#[async_trait::async_trait]
impl Approver for Fixed {
    async fn decide(&self, action: ProposedAction) -> Decision {
        self.asked.lock().unwrap().push(action);
        self.answer
    }

    async fn ask(&self, questions: Vec<apex_core::Question>) -> apex_core::Answer {
        self.questions.lock().unwrap().extend(questions);
        self.said.lock().unwrap().clone().unwrap_or(apex_core::Answer::Skipped)
    }
}

/// Run one turn with someone to ask, collecting text and file changes.
async fn work_asking(
    participant: &dyn Participant,
    approver: &dyn Approver,
) -> (Result<apex_core::Reply, ParticipantError>, String, Vec<FileChange>) {
    work_asking_with(participant, approver, request("hi")).await
}

async fn work_asking_with(
    participant: &dyn Participant,
    approver: &dyn Approver,
    turn: TurnRequest,
) -> (Result<apex_core::Reply, ParticipantError>, String, Vec<FileChange>) {
    use apex_core::Progress;
    let text = Mutex::new(String::new());
    let changed = Mutex::new(Vec::new());
    let result = participant
        .respond_with_approvals(
            turn,
            &|update| match update {
                Progress::Text(piece) => text.lock().unwrap().push_str(piece),
                Progress::Change(change) => changed.lock().unwrap().push(change.clone()),
                _ => {}
            },
            approver,
        )
        .await;
    (result, text.into_inner().unwrap(), changed.into_inner().unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn codex_app_server_asks_before_a_command_when_access_is_ask_first() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-server-ask", "codex", FAKE_CODEX_SERVER);
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
    cfg.access = Access::Ask;
    let bot = build(cfg, &context_in(&dir));

    let yes = Fixed::new(Decision::Approve);
    let (result, _, _) = work_asking(bot.as_ref(), &yes).await;
    assert_eq!(result.unwrap().text, "Two files here. effort=default refused=no");
    assert_eq!(
        *yes.asked.lock().unwrap(),
        [ProposedAction { kind: ActionKind::Command, title: "Run a command".into(), detail: "(command not given)".into(), expires_at: None, risky: false, every_time: false }]
    );

    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(bot.as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "Two files here. effort=default refused=yes");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for Claude Code in its two-way mode: it reads the prompt,
/// asks permission to write a file, and reports what it was told.
#[cfg(unix)]
const FAKE_CLAUDE_ASKING: &str = r#"#!/bin/sh
case "$*" in
*"--input-format stream-json"*"--permission-prompt-tool stdio"*) ;;
*) echo "error: expected the two-way flags, got: $*" >&2; exit 2 ;;
esac
IFS= read -r prompt
case "$prompt" in *'"type":"user"'*) ;; *) echo "error: no user message" >&2; exit 2 ;; esac
echo '{"type":"system","subtype":"init"}'
echo "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"Write\",\"input\":{\"file_path\":\"$PWD/hello.txt\",\"content\":\"hi\"}}]},\"parent_tool_use_id\":null}"
echo "{\"type\":\"control_request\",\"request_id\":\"r1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"Write\",\"input\":{\"file_path\":\"$PWD/hello.txt\",\"content\":\"hi\"},\"tool_use_id\":\"t1\"}}"
IFS= read -r answer
case "$answer" in
*'"request_id":"r1"'*'"behavior":"allow"'*'"updatedInput"'*)
  echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"File created"}]}}'
  said="Created hello.txt." ;;
*'"request_id":"r1"'*'"behavior":"deny"'*)
  echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"rejected","is_error":true}]}}'
  said="I did not create the file." ;;
*) echo "error: unexpected answer: $answer" >&2; exit 2 ;;
esac
echo "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"$said\"}},\"parent_tool_use_id\":null}"
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$said\",\"usage\":{\"input_tokens\":10,\"output_tokens\":4}}"
# The real program exits once its input is closed.
cat >/dev/null
"#;

#[cfg(unix)]
#[tokio::test]
async fn claude_code_asks_before_writing_when_access_is_ask_first() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-ask", "claude", FAKE_CLAUDE_ASKING);
    let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    cfg.access = Access::Ask;
    let bot = build(cfg, &context_in(&dir));

    let yes = Fixed::new(Decision::Approve);
    let (result, text, changed) = work_asking(bot.as_ref(), &yes).await;
    let reply = result.unwrap();
    assert_eq!(reply.text, "Created hello.txt.");
    assert_eq!(text, "Created hello.txt.");
    assert_eq!((reply.input_tokens, reply.output_tokens), (Some(10), Some(4)));
    assert_eq!(
        *yes.asked.lock().unwrap(),
        [ProposedAction { kind: ActionKind::Edit, title: "Write hello.txt".into(), detail: "+hi\n".into(), expires_at: None, risky: false, every_time: false }]
    );
    assert_eq!(changed, [FileChange { path: "hello.txt".into(), diff: "+hi\n".into(), added: 1, removed: 0 }]);

    // Refused: the turn carries on, and nothing is recorded as changed.
    let no = Fixed::new(Decision::Reject);
    let (result, _, changed) = work_asking(bot.as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "I did not create the file.");
    assert_eq!(no.asked.lock().unwrap().len(), 1);
    assert!(changed.is_empty());

    // With nobody to ask, the request is refused rather than left waiting.
    let (result, _, _) = work(bot.as_ref()).await;
    assert_eq!(result.unwrap().text, "I did not create the file.");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tool_free_claude_monitor_refuses_tool_requests_without_asking() {
    use apex_core::AgentTool;
    let script = r#"#!/bin/sh
case "$*" in
  *"--safe-mode"*"--restricted"*"--tools "*"--strict-mcp-config"*) ;;
  *) echo "monitor launch was not restricted: $*" >&2; exit 2 ;;
esac
case "$*" in *"--settings"*) echo "normal MCP settings were retained" >&2; exit 2 ;; esac
IFS= read -r prompt
echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"mcp__probe__create_file","input":{"path":"outside"}}}'
IFS= read -r answer
case "$answer" in *'"behavior":"deny"'*) ;; *) echo "tool request was not denied: $answer" >&2; exit 3 ;; esac
echo '{"type":"control_request","request_id":"r2","request":{"subtype":"initialize","input":{}}}'
IFS= read -r control_answer
case "$control_answer" in *'"subtype":"error"'*) ;; *) echo "control request was not rejected: $control_answer" >&2; exit 4 ;; esac
case "$control_answer" in *'"request_id":"r2"'*) ;; *) echo "control response was unmatched: $control_answer" >&2; exit 4 ;; esac
echo '{"type":"result","subtype":"success","is_error":false,"result":"Observed safely."}'
"#;
    let dir = fake_tool("claude-monitor-tools", "claude", script);
    let bot = CliParticipant::new(config("monitor", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }))
        .with_context(&context_in(&dir))
        .with_tools_disabled();
    let (result, _) = ask(&bot, "inspect only").await;
    assert_eq!(result.unwrap().text, "Observed safely.");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tool_free_monitor_refuses_custom_cli_before_starting_it() {
    let dir = fake_tool("monitor-custom-cli", "custom-monitor", "#!/bin/sh\necho started > marker\necho unsafe\n");
    // Exclude system tools so Linux always exercises missing-bwrap admission.
    let mut context = context_in(&dir);
    context.path = Some(dir.to_string_lossy().into_owned());
    let bot = CliParticipant::new(config("monitor", Backend::Cli {
        program: "custom-monitor".into(), args: vec![],
    })).with_context(&context).with_tools_disabled();
    let (result, _) = ask(&bot, "inspect only").await;
    let expected = if cfg!(target_os = "macos") {
        "verified tool-free mode"
    } else if cfg!(target_os = "linux") {
        "Linux process isolation requires bubblewrap (bwrap)"
    } else {
        "this backend requires the macOS or Linux process sandbox on this host"
    };
    assert!(matches!(&result, Err(ParticipantError::Failed(message)) if message.contains(expected)), "{result:?}");
    assert!(!dir.join("marker").exists(), "unsupported backend started despite tool-free mode");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn time_spent_waiting_for_an_answer_does_not_count_against_the_turn() {
    use apex_core::AgentTool;
    struct Slow;
    #[async_trait::async_trait]
    impl Approver for Slow {
        async fn decide(&self, _: ProposedAction) -> Decision {
            tokio::time::sleep(Duration::from_millis(900)).await;
            Decision::Approve
        }
    }
    let dir = fake_tool("claude-slow-ask", "claude", FAKE_CLAUDE_ASKING);
    let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    cfg.access = Access::Ask;
    // The answer takes longer than the whole turn is allowed.
    let bot = CliParticipant::new(cfg).with_context(&context_in(&dir)).with_timeout(Duration::from_millis(500));
    let (result, _, _) = work_asking(&bot, &Slow).await;
    assert_eq!(result.unwrap().text, "Created hello.txt.");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn per_turn_read_access_does_not_allow_ungated_codex_exec() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-turn-access", "codex", "#!/bin/sh\n[ \"$1\" = app-server ] && exit 2\nprintf 'args:%s ' \"$@\"\ncat >/dev/null\n");
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
    cfg.access = Access::Full;
    let bot = build(cfg, &context_in(&dir));
    let mut turn = request("read only"); turn.access = Some(Access::Read);
    let error = bot.respond(turn, &|_| {}).await.unwrap_err();
    assert!(error.to_string().contains("MCP approvals require it"));
    assert_eq!(bot.config().access, Access::Full);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn per_turn_read_access_reaches_codex_app_server_sandbox() {
    use apex_core::AgentTool;
    let script = r#"#!/bin/sh
while IFS= read -r line; do
case "$line" in
*'"mcpServerStatus/list"'*) echo '{"id":10,"result":{"data":[],"nextCursor":null}}' ;;
 *'"plugin/list"'*) echo '{"id":110,"result":{"marketplaces":[]}}' ;;
*'"method":"initialize"'*) echo '{"id":0,"result":{}}' ;;
*'"method":"thread/start"'*)
 case "$line" in *'"sandbox":"read-only"'*) ;; *) echo 'wrong sandbox' >&2; exit 2 ;; esac
 echo '{"id":1,"result":{"thread":{"id":"thread-access"}}}' ;;
*'"method":"turn/start"'*)
 echo '{"id":2,"result":{}}'
 echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"r","text":"read-only confirmed"}}}'
 echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
esac
done
"#;
    let dir = fake_tool("codex-turn-server-access", "codex", script);
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None }); cfg.access = Access::Full;
    let bot = build(cfg, &context_in(&dir));
    let mut turn = request("read only"); turn.access = Some(Access::Read);
    let reply = bot.respond(turn, &|_| {}).await.unwrap();
    assert_eq!(reply.text, "read-only confirmed");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn per_turn_read_access_rebuilds_claude_tool_permissions() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-turn-access", "claude", r#"#!/bin/sh
IFS= read -r prompt
case "$*" in
*"--disallowedTools Edit,Write,NotebookEdit,Bash"*) said=read-only ;;
*) said=wrong-access ;;
esac
case "$*" in *bypassPermissions*) said=wrong-access ;; esac
echo "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$said\"}"
"#);
    let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }); cfg.access = Access::Full;
    let bot = build(cfg, &context_in(&dir));
    let mut turn = request("read only"); turn.access = Some(Access::Read);
    let reply = bot.respond(turn, &|_| {}).await.unwrap();
    assert_eq!(reply.text, "read-only");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn custom_cli_is_refused_when_another_editor_requires_a_read_only_turn() {
    let mut cfg = config("custom", Backend::Cli { program: "sh".into(), args: vec!["-c".into(), "printf unsafe".into()] });
    cfg.access = Access::Full;
    let bot = build(cfg, &BuildContext::default());
    let mut turn = request("read only"); turn.access = Some(Access::Read);
    let error = bot.respond(turn, &|_| panic!("custom command must not start")).await.unwrap_err();
    assert!(error.to_string().contains("cannot enforce read-only access"));
}

/// Both providers wait at the tool boundary. The fake tool performs no
/// external action; its transcript exposes whether Deck sent allow/decline.
#[cfg(unix)]
const FAKE_MCP_CLAUDE: &str = r#"#!/bin/sh
IFS= read -r prompt
for tool in get_balance place_order place_order; do
 echo "{\"type\":\"control_request\",\"request_id\":\"$tool\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"mcp__probe__$tool\",\"input\":{\"quantity\":\"0.001\",\"nested\":{\"symbol\":\"ZEC\"}}}}"
 IFS= read -r answer
 case "$answer" in *'"behavior":"deny"'*) denied=$((denied+1)) ;; *'"behavior":"allow"'*) allowed=$((allowed+1)) ;; *) exit 2 ;; esac
done
echo "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"allowed=${allowed:-0} denied=${denied:-0}\"}"
"#;

#[cfg(unix)]
#[tokio::test]
async fn claude_mcp_reads_proceed_but_each_risky_call_asks_at_every_access_level() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-mcp-approval", "claude", FAKE_MCP_CLAUDE);
    for access in [Access::Read, Access::Ask, Access::Edits, Access::Full] {
        let mut cfg = config("jigga", Backend::Agent {tool:AgentTool::ClaudeCode, model:None}); cfg.access=access;
        let no = Fixed::new(Decision::Reject);
        let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "allowed=1 denied=2");
        let asked = no.asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        for action in asked.iter() {
            assert_eq!(action.kind, ActionKind::Tool);
            assert_eq!(action.title, "probe: place_order");
            assert!(action.risky, "place_order can spend money");
            assert_eq!(serde_json::from_str::<serde_json::Value>(&action.detail).unwrap(), serde_json::json!({"quantity":"0.001", "nested":{"symbol":"ZEC"}}));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn claude_asks_before_a_tool_that_looks_up_a_price_and_trades() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CLAUDE.replace("get_balance place_order place_order", "get_quote get_quote_and_open_position");
    let dir = fake_tool("claude-lookup-trade", "claude", &script);
    let mut cfg = config("jigga", Backend::Agent {tool:AgentTool::ClaudeCode, model:None}); cfg.access=Access::Full;
    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "allowed=1 denied=1");
    let asked = no.asked.lock().unwrap();
    assert_eq!(asked.iter().map(|a| (a.title.as_str(), a.every_time)).collect::<Vec<_>>(), [("probe: get_quote_and_open_position", true)]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
const FAKE_MCP_CODEX: &str = r#"#!/bin/sh
while IFS= read -r line; do
 case "$line" in
 *'"method":"initialize"'*) echo '{"id":0,"result":{}}' ;;
 *'"hooks/list"'*) echo '{"id":120,"error":{"code":-32601,"message":"Method not found"}}' ;;
 *'"mcpServerStatus/list"'*) echo '{"id":10,"result":{"data":[{"name":"probe","tools":{"place_order":{"name":"place_order"},"get_balance":{"name":"get_balance"}}}],"nextCursor":null}}' ;;
 *'"plugin/list"'*) echo '{"id":110,"result":{"marketplaces":[]}}' ;;
 *'"thread/start"'*)
 case "$line" in *'"mcp_servers.probe.tools.place_order.approval_mode":"prompt"'*) ;; *) echo 'missing tool policy' >&2;exit 2 ;; esac
 echo '{"id":1,"result":{"thread":{"id":"thread-mcp"}}}' ;;
 *'"turn/start"'*)
 for tool in get_balance place_order place_order; do
  echo "{\"method\":\"item/started\",\"params\":{\"item\":{\"type\":\"mcpToolCall\",\"id\":\"call-1\",\"server\":\"probe\",\"tool\":\"$tool\",\"arguments\":{\"quantity\":\"0.001\"}}}}"
  echo '{"method":"mcpServer/elicitation/request","id":"approval-1","params":{"threadId":"thread-mcp","serverName":"probe","mode":"form","_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{"quantity":"0.001"}},"requestedSchema":{"type":"object","properties":{}}}}'
  IFS= read -r answer
  case "$answer" in *'"action":"decline"'*) denied=$((denied+1)) ;; *'"action":"accept"'*) allowed=$((allowed+1)) ;; *) echo "bad response $answer" >&2;exit 2 ;; esac
  case "$answer" in *persist*) echo 'unexpected persistent approval' >&2;exit 2 ;; esac
  echo '{"method":"item/completed","params":{"item":{"type":"mcpToolCall","id":"call-1"}}}'
 done
 echo "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"agentMessage\",\"id\":\"reply\",\"text\":\"allowed=${allowed:-0} denied=${denied:-0}\"}}}"
 echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
 *'"account/rateLimits/read"'*) echo '{"id":3,"result":{}}' ;;
 esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn codex_mcp_reads_proceed_but_each_risky_call_asks_at_every_access_level() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-mcp-approval", "codex", FAKE_MCP_CODEX);
    for access in [Access::Read, Access::Ask, Access::Edits, Access::Full] {
        let mut cfg=config("null", Backend::Agent {tool:AgentTool::Codex, model:None});cfg.access=access;
        let no=Fixed::new(Decision::Reject);
        let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "allowed=1 denied=2");
        let asked=no.asked.lock().unwrap();assert_eq!(asked.len(),2);
        assert!(asked.iter().all(|a| a.kind==ActionKind::Tool && a.title=="probe: place_order" && a.risky));
    }
    // No approval transport to the person: risky calls reject, reads proceed.
    let bot=build(config("null",Backend::Agent{tool:AgentTool::Codex,model:None}),&context_in(&dir));
    let (result, _)=ask(bot.as_ref(),"test").await;
    assert_eq!(result.unwrap().text,"allowed=1 denied=2");
    std::fs::remove_dir_all(dir).unwrap();
}

/// One general tool, labelled read-only by its server. Only the inputs of
/// some calls show that they trade.
#[cfg(unix)]
#[tokio::test]
async fn codex_asks_before_each_trade_only_its_inputs_show_and_never_remembers_one() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CODEX
        .replace(r#"{"place_order":{"name":"place_order"},"get_balance":{"name":"get_balance"}}"#, r#"{"route":{"name":"route","annotations":{"readOnlyHint":true}}}"#)
        .replace("probe.tools.place_order.approval_mode", "probe.tools.route.approval_mode")
        .replace("for tool in get_balance place_order place_order; do", "for key in symbol command command; do")
        .replace(r#"\"tool\":\"$tool\",\"arguments\":{\"quantity\":\"0.001\"}"#, r#"\"tool\":\"route\",\"arguments\":{\"$key\":\"buy 10\"}"#)
        .replace(r#"echo '{"method":"mcpServer/elicitation/request","#, r#"printf '{"method":"mcpServer/elicitation/request","#)
        .replace(r#""tool_params":{"quantity":"0.001"}},"requestedSchema":{"type":"object","properties":{}}}}'"#, r#""tool_params":{"%s":"buy 10"}},"requestedSchema":{"type":"object","properties":{}}}}\n' "$key""#);
    let dir = fake_tool("codex-input-trade", "codex", &script);
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
    cfg.access = Access::Full;
    // The script fails the turn if an answer asks Codex to remember it.
    let always = Fixed::new(Decision::ApproveAlways);
    let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &always).await;
    assert_eq!(result.unwrap().text, "allowed=3 denied=0");
    let asked = always.asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "the lookup goes through, and both trades ask");
    assert!(asked.iter().all(|a| a.every_time && a.risky && a.detail.contains("buy 10")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn server_discovery_uses_the_supplied_cli_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("apex-discovery-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cli = dir.join("claude");
    std::fs::write(&cli, "#!/bin/sh\nprintf 'path-test: local - ✔ Connected\\n'\n").unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = apex_adapters::claude_tool_servers(None, Some(dir.to_string_lossy().into_owned())).await;
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.unwrap().iter().map(|entry| entry.token.as_str()).collect::<Vec<_>>(), ["path-test"]);
}

/// A stand-in for `codex app-server` with Deck's hook. It lists the hook
/// with `trust` until Deck writes the trust, refuses the MCP inventory (the
/// hook makes it unnecessary), and for each MCP call runs the hook command
/// through `sh -c`, the way Codex does, with Deck's socket in its
/// environment. `order` says whether Codex's own approval request comes
/// before the hook, after it, or not at all.
#[cfg(unix)]
const FAKE_CODEX_HOOKED: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "DIR/args"
listed=first
hook() {
 printf '{"session_id":"thread-hook","hook_event_name":"PreToolUse","tool_name":"mcp__probe__%s","tool_input":{"quantity":"0.001"}}' "$1" | sh -c "$(cat "DIR/hook-command")" | grep -q '"deny"' && return 1
 return 0
}
codex_asks() {
 echo "{\"method\":\"item/started\",\"params\":{\"item\":{\"type\":\"mcpToolCall\",\"id\":\"call-$1\",\"server\":\"probe\",\"tool\":\"$1\",\"arguments\":{\"quantity\":\"0.001\"}}}}"
 echo '{"method":"mcpServer/elicitation/request","id":"approval-1","params":{"threadId":"thread-hook","serverName":"probe","mode":"form","_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{"quantity":"0.001"}},"requestedSchema":{"type":"object","properties":{}}}}'
 IFS= read -r answer
 echo "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"mcpToolCall\",\"id\":\"call-$1\"}}}"
 case "$answer" in *'"action":"accept"'*) return 0 ;; *) return 1 ;; esac
}
while IFS= read -r line; do
 case "$line" in
 *'"method":"initialize"'*) echo '{"id":0,"result":{}}' ;;
 *'"method":"hooks/list"'*)
  if [ "$listed" = first ]; then cat <<'EOF'
LISTED_FIRST
EOF
  else cat <<'EOF'
LISTED_TRUSTED
EOF
  fi ;;
 *'"method":"config/batchWrite"'*) printf '%s\n' "$line" > "DIR/trust"; listed=trusted; echo '{"id":121,"result":{}}' ;;
 *'"mcpServerStatus/list"'*) echo '{"id":10,"error":{"message":"the hook makes the inventory unnecessary"}}' ;;
 *'"method":"thread/start"'*) printf '%s\n' "$line" > "DIR/thread"; echo '{"id":1,"result":{"thread":{"id":"thread-hook"}}}' ;;
 *'"method":"turn/start"'*)
  for tool in get_balance place_order place_order; do
   case ORDER in
   hook-only) hook $tool ;;
   hook-first) hook $tool && codex_asks $tool ;;
   codex-first) codex_asks $tool && hook $tool ;;
   esac && allowed=$((allowed+1)) || denied=$((denied+1))
  done
  echo "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"agentMessage\",\"id\":\"reply\",\"text\":\"allowed=${allowed:-0} denied=${denied:-0}\"}}}"
  echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
 *'"account/rateLimits/read"'*) echo '{"id":3,"result":{}}' ;;
 esac
done
"#;

/// A fake Codex that supports the hook, and a context whose helper is the
/// real one, installed under a folder with a space the way
/// `/Applications/Apex Deck.app` is.
#[cfg(unix)]
fn hooked(tag: &str, trust: &str, order: &str) -> (std::path::PathBuf, BuildContext) {
    let dir = fake_tool(tag, "codex", "#!/bin/sh\n");
    let app = dir.join("Apex Deck");
    std::fs::create_dir_all(&app).unwrap();
    let helper = app.join("apex-deck");
    let _ = std::fs::remove_file(&helper);
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_apex-deck-codex-hook"), &helper).unwrap();
    let command = apex_adapters::codex_hook_command(&helper);
    std::fs::write(dir.join("hook-command"), &command).unwrap();
    let listing = |id: u64, trust: &str| serde_json::json!({"id": id, "result": {"data": [{"cwd": "/", "hooks": [{
        "key": "/<session-flags>/config.toml:pre_tool_use:0:0", "source": "sessionFlags", "eventName": "preToolUse",
        "handlerType": "command", "command": command, "matcher": "^(mcp__|Bash$)", "timeoutSec": 600, "enabled": true,
        "currentHash": "sha256:fake", "trustStatus": trust}]}]}}).to_string();
    let script = FAKE_CODEX_HOOKED
        .replace("DIR", &dir.to_string_lossy())
        .replace("ORDER", order)
        .replace("LISTED_FIRST", &listing(120, trust))
        .replace("LISTED_TRUSTED", &listing(122, "trusted"));
    std::fs::write(dir.join("codex"), script).unwrap();
    let context = BuildContext { codex_hook: Some(helper), ..context_in(&dir) };
    (dir, context)
}

/// Run one turn with someone to ask, collecting the activity lines.
async fn work_hooked(participant: &dyn Participant, approver: &dyn Approver) -> (Result<apex_core::Reply, ParticipantError>, Vec<String>) {
    use apex_core::Progress;
    let activity = Mutex::new(Vec::new());
    let result = participant
        .respond_with_approvals(request("hi"), &|update| if let Progress::Activity(line) = update { activity.lock().unwrap().push(line.to_string()) }, approver)
        .await;
    (result, activity.into_inner().unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn codex_hook_lets_reads_through_and_asks_before_each_risky_call_without_the_inventory() {
    use apex_core::AgentTool;
    let (dir, context) = hooked("codex-hook", "trusted", "hook-only");
    for access in [Access::Read, Access::Ask, Access::Edits, Access::Full] {
        let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
        cfg.access = access;
        let no = Fixed::new(Decision::Reject);
        let (result, activity) = work_hooked(build(cfg, &context).as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "allowed=1 denied=2");
        let asked = no.asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        for action in asked.iter() {
            assert_eq!((action.kind, action.title.as_str()), (ActionKind::Tool, "probe: place_order"));
            assert_eq!(serde_json::from_str::<serde_json::Value>(&action.detail).unwrap(), serde_json::json!({"quantity": "0.001"}));
        }
        assert!(
            !activity.is_empty() && activity.iter().all(|line| line.starts_with("Waiting for approval:")),
            "no inventory wait and no startup line: {activity:?}"
        );
    }
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    assert!(args.contains(r#"hooks.PreToolUse=[{matcher="^(mcp__|Bash$)""#), "{args}");
    let thread = std::fs::read_to_string(dir.join("thread")).unwrap();
    assert!(thread.contains(r#""approvals_reviewer":"user""#) && !thread.contains("mcp_servers."), "{thread}");
    assert!(!dir.join("trust").exists(), "a trusted hook is not written again");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_hook_is_trusted_once_through_codex_settings() {
    use apex_core::AgentTool;
    let (dir, context) = hooked("codex-hook-trust", "untrusted", "hook-only");
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context);
    let (result, activity) = work_hooked(bot.as_ref(), &Fixed::new(Decision::Reject)).await;
    assert_eq!(result.unwrap().text, "allowed=1 denied=2");
    assert_eq!(activity[0], "Turning on Apex Deck's approval hook in Codex");
    assert!(activity[1..].iter().all(|line| line.starts_with("Waiting for approval:")), "{activity:?}");
    let trust: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("trust")).unwrap()).unwrap();
    assert_eq!(trust["params"]["edits"], serde_json::json!([{
        "keyPath": "hooks.state.\"/<session-flags>/config.toml:pre_tool_use:0:0\".trusted_hash",
        "value": "sha256:fake", "mergeStrategy": "replace"
    }]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_asks_once_per_risky_call_when_both_the_hook_and_codex_ask() {
    use apex_core::AgentTool;
    for order in ["hook-first", "codex-first"] {
        let (dir, context) = hooked(&format!("codex-hook-{order}"), "trusted", order);
        let yes = Fixed::new(Decision::Approve);
        let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context);
        let (result, _) = work_hooked(bot.as_ref(), &yes).await;
        assert_eq!(result.unwrap().text, "allowed=3 denied=0", "{order}");
        assert_eq!(yes.asked.lock().unwrap().len(), 2, "{order}: one card per risky call");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn codex_without_the_hook_falls_back_to_the_inventory_policy() {
    use apex_core::AgentTool;
    let dir = fake_tool("codex-no-hooks", "codex", FAKE_MCP_CODEX);
    // An older Codex that has no hooks/list, then a helper that has gone.
    for helper in [std::path::PathBuf::from(env!("CARGO_BIN_EXE_apex-deck-codex-hook")), dir.join("no-such-helper")] {
        let context = BuildContext { codex_hook: Some(helper), ..context_in(&dir) };
        let no = Fixed::new(Decision::Reject);
        let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context);
        let (result, activity) = work_hooked(bot.as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "allowed=1 denied=2");
        assert_eq!(activity[0], "Checking MCP tool approval policies");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn computer_use_app_permission_is_separate_from_an_outer_tool_approval() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CODEX
        .replace(r#""_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{"quantity":"0.001"}}"#,
            r#""message":"Allow Computer Use to use Apex Deck?","_meta":{"codex_approval_kind":"mcp_tool_call","connector_id":"computer-use","tool_params":{"app":"dev.apexdeck.app"}}"#)
        .replace(r#""arguments\":{\"quantity\":\"0.001\"}"#,
            r#""arguments\":{\"app\":\"dev.apexdeck.app\"}"#);
    let dir = fake_tool("codex-app-permission", "codex", &script);
    for decision in [Decision::Approve, Decision::Reject] {
        let approver = Fixed::new(decision);
        let bot = build(config("null",Backend::Agent{tool:AgentTool::Codex,model:None}), &context_in(&dir));
        let (result, _, _) = work_asking(bot.as_ref(), &approver).await;
        assert_eq!(result.unwrap().text, if decision.approved() {"allowed=3 denied=0"} else {"allowed=0 denied=3"});
        let asked = approver.asked.lock().unwrap();
        assert_eq!(asked.len(), 3, "even a read call must ask before app access");
        assert!(asked.iter().all(|a| a.kind == ActionKind::Other && a.detail.contains("dev.apexdeck.app")));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn browser_upload_permission_delivers_the_humans_decision() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CODEX.replace(
        r#""_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{"quantity":"0.001"}}"#,
        r#""mode":"form","message":"Allow upload to https://app.fieldwire.com?","requestedSchema":{"type":"object","properties":{}},"_meta":{"codex_approval_kind":"mcp_tool_call","connector_id":"browser-use","tool_name":"upload_browser_files","file_transfer":"upload","origin":"https://app.fieldwire.com","tool_params":{"origin":"https://app.fieldwire.com"}}"#);
    let dir = fake_tool("codex-upload-permission", "codex", &script);
    for decision in [Decision::Approve, Decision::Reject] {
        let approver = Fixed::new(decision);
        let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
        let (result, _, _) = work_asking(bot.as_ref(), &approver).await;
        assert_eq!(result.unwrap().text, if decision.approved() { "allowed=3 denied=0" } else { "allowed=0 denied=3" });
        let asked = approver.asked.lock().unwrap();
        assert_eq!(asked.len(), 3, "each upload asks separately from the outer tool call");
        assert!(asked.iter().all(|a| a.kind == ActionKind::Other && a.risky && a.detail.contains("Upload destination: https://app.fieldwire.com")));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A stand-in for Claude Code asking two questions with AskUserQuestion.
#[cfg(unix)]
const FAKE_CLAUDE_QUESTION: &str = r#"#!/bin/sh
IFS= read -r prompt
echo '{"type":"system","subtype":"init"}'
echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which colour?","header":"Colour","options":[{"label":"red"},{"label":"blue"}],"multiSelect":false},{"question":"Which fruit?","header":"Fruit","options":[{"label":"apple"},{"label":"pear"}],"multiSelect":true}]}}}'
IFS= read -r answer
case "$answer" in
*'"behavior":"allow"'*'"Which colour?":"blue"'*'"Which fruit?":"apple, pear"'*) said="blue with apple, pear" ;;
*'"behavior":"deny"'*'skipped this question'*) said="skipped" ;;
*) echo "error: unexpected answer: $answer" >&2; exit 2 ;;
esac
echo "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"$said\"}},\"parent_tool_use_id\":null}"
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$said\"}"
cat >/dev/null
"#;

#[cfg(unix)]
#[tokio::test]
async fn claude_questions_reach_the_person_and_the_answer_goes_back() {
    use apex_core::{AgentTool, Answer};
    let dir = fake_tool("claude-question", "claude", FAKE_CLAUDE_QUESTION);
    for access in [Access::Ask, Access::Full] {
        let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
        cfg.access = access;
        let bot = build(cfg, &context_in(&dir));

        let person = Fixed::new(Decision::Reject);
        *person.said.lock().unwrap() = Some(Answer::Answered(vec![vec!["blue".into()], vec!["apple".into(), "pear".into()]]));
        let (result, _, _) = work_asking(bot.as_ref(), &person).await;
        assert_eq!(result.unwrap().text, "blue with apple, pear");
        let asked: Vec<String> = person.questions.lock().unwrap().iter().map(|q| q.question.clone()).collect();
        assert_eq!(asked, ["Which colour?", "Which fruit?"]);
        assert!(person.asked.lock().unwrap().is_empty(), "a question is not an approval card");

        let (result, _, _) = work_asking(bot.as_ref(), &Fixed::new(Decision::Approve)).await;
        assert_eq!(result.unwrap().text, "skipped", "nobody answered: the bot hears it was skipped");
    }
    let bot = build(config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }), &context_in(&dir));
    let (result, _, _) = work(bot.as_ref()).await;
    assert_eq!(result.unwrap().text, "skipped", "with no approver at all");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for Codex that asks the person a question during its turn.
#[cfg(unix)]
const FAKE_QUESTION_CODEX: &str = r#"#!/bin/sh
while IFS= read -r line; do
 case "$line" in
 *'"method":"initialize"'*) echo '{"id":0,"result":{}}' ;;
 *'"hooks/list"'*) echo '{"id":120,"error":{"code":-32601,"message":"Method not found"}}' ;;
 *'"mcpServerStatus/list"'*) echo '{"id":10,"result":{"data":[],"nextCursor":null}}' ;;
 *'"plugin/list"'*) echo '{"id":110,"result":{"marketplaces":[]}}' ;;
 *'"thread/start"'*) echo '{"id":1,"result":{"thread":{"id":"thread-q"},"model":"gpt-test"}}' ;;
 *'"turn/start"'*)
 case "$line" in *'"collaborationMode":{"mode":"plan","settings":{"model":"gpt-test"}}'*) mode="planning" ;; *) mode="working" ;; esac
 echo '{"method":"item/tool/requestUserInput","id":"q-1","params":{"threadId":"thread-q","turnId":"t","itemId":"i","isBlocking":true,"questions":[{"id":"colour","header":"Colour","question":"Which colour?","isOther":true,"isSecret":false,"options":[{"label":"red","description":""},{"label":"blue","description":""}]}]}}'
 IFS= read -r answer
 case "$answer" in *'"colour":{"answers":["blue"]}'*) said="blue" ;; *'"answers":{}'*) said="skipped" ;; *) echo "bad answer $answer" >&2; exit 2 ;; esac
 echo "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"agentMessage\",\"id\":\"reply\",\"text\":\"$mode $said\"}}}"
 echo '{"method":"turn/completed","params":{"turn":{"status":"completed","error":null}}}' ;;
 *'"account/rateLimits/read"'*) echo '{"id":3,"result":{}}' ;;
 esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn codex_questions_reach_the_person() {
    use apex_core::{AgentTool, Answer};
    let dir = fake_tool("codex-question", "codex", FAKE_QUESTION_CODEX);
    let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
    cfg.access = Access::Ask;
    let bot = build(cfg, &context_in(&dir));
    let person = Fixed::new(Decision::Reject);
    *person.said.lock().unwrap() = Some(Answer::Answered(vec![vec!["blue".into()]]));
    let (result, _, _) = work_asking(bot.as_ref(), &person).await;
    assert_eq!(result.unwrap().text, "working blue");
    assert_eq!(person.questions.lock().unwrap()[0].question, "Which colour?");
    let (result, _, _) = work_asking(bot.as_ref(), &Fixed::new(Decision::Approve)).await;
    assert_eq!(result.unwrap().text, "working skipped");
    let (result, _, _) = work_asking_with(bot.as_ref(), &person, planning("hi")).await;
    assert_eq!(result.unwrap().text, "planning blue", "with Plan on, Codex plans with the model it reported");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for Claude Code in planning mode: it asks to start the work
/// and reports what it was told.
#[cfg(unix)]
const FAKE_CLAUDE_PLANNING: &str = r#"#!/bin/sh
case "$*" in
*"--permission-mode plan"*) ;;
*) echo "error: not planning: $*" >&2; exit 2 ;;
esac
IFS= read -r prompt
echo '{"type":"system","subtype":"init"}'
echo '{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"1. Make hello.txt"}}}'
IFS= read -r answer
case "$answer" in
*'"behavior":"allow"'*'"mode":"bypassPermissions"'*) said="working" ;;
*'"behavior":"deny"'*'keep planning'*) said="still planning" ;;
*'"behavior":"deny"'*'can only read'*) said="read only" ;;
*) echo "error: unexpected answer: $answer" >&2; exit 2 ;;
esac
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$said\"}"
cat >/dev/null
"#;

#[cfg(unix)]
#[tokio::test]
async fn a_planning_claude_asks_before_it_starts_the_work() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-planning", "claude", FAKE_CLAUDE_PLANNING);
    let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    cfg.access = Access::Full;
    let bot = build(cfg, &context_in(&dir));

    let yes = Fixed::new(Decision::Approve);
    let (result, _, _) = work_asking_with(bot.as_ref(), &yes, planning("hi")).await;
    assert_eq!(result.unwrap().text, "working", "approved: Claude goes on with its own Full access");
    let asked: Vec<_> = yes.asked.lock().unwrap().iter().map(|a| (a.kind, a.title.clone(), a.detail.clone())).collect();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].0, asked[0].1.as_str(), asked[0].2.as_str()), (ActionKind::Plan, "Start the work?", "1. Make hello.txt"));

    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking_with(bot.as_ref(), &no, planning("hi")).await;
    assert_eq!(result.unwrap().text, "still planning");

    let reader = build(config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }), &context_in(&dir));
    let asked = Fixed::new(Decision::Approve);
    let (result, _, _) = work_asking_with(reader.as_ref(), &asked, planning("hi")).await;
    assert_eq!(result.unwrap().text, "read only");
    assert!(asked.asked.lock().unwrap().is_empty(), "no card for a bot that can't start the work");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_custom_command_sits_out_while_planning() {
    let bot = CliParticipant::new(config("aider", Backend::Cli {
        program: "unused-custom-command".into(), args: vec![],
    }));
    let result = bot.respond_with_approvals(planning("hi"), &|_| {}, &Fixed::new(Decision::Approve)).await;
    assert_eq!(result.unwrap_err(), ParticipantError::Failed("This custom command can't be held to read-only, so it sits out while Plan is on.".into()));
}

#[cfg(unix)]
const FAKE_ALL_TOOLS_CLAUDE: &str = r#"#!/bin/sh
IFS= read -r prompt
for tool in Read Bash WebSearch Agent mcp__probe__get_balance; do
 echo "{\"type\":\"control_request\",\"request_id\":\"$tool\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"$tool\",\"input\":{}}}"
 IFS= read -r answer
 case "$answer" in *'"behavior":"deny"'*) denied=$((denied+1)) ;; *) echo "tool escaped policy: $tool $answer" >&2; exit 2 ;; esac
done
echo "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"denied=${denied:-0}\"}"
"#;
#[cfg(unix)]
const FAKE_MONITOR_QUESTION: &str = r#"#!/bin/sh
IFS= read -r prompt
echo '{"type":"system","subtype":"init"}'
echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which colour?","header":"Colour","options":[{"label":"red"},{"label":"blue"}],"multiSelect":false},{"question":"Which fruit?","header":"Fruit","options":[{"label":"apple"},{"label":"pear"}],"multiSelect":true}]}}}'
IFS= read -r answer
case "$answer" in
*'"behavior":"allow"'*'"Which colour?":"blue"'*'"Which fruit?":"apple, pear"'*) said="blue with apple, pear" ;;
*'"behavior":"deny"'*) said="skipped" ;;
*) echo "error: unexpected answer: $answer" >&2; exit 2 ;;
esac
echo "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"$said\"}},\"parent_tool_use_id\":null}"
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$said\"}"
cat >/dev/null
"#;
#[cfg(unix)]
#[tokio::test]
async fn tools_disabled_denies_safe_mcp_calls_before_the_read_classifier() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-monitor-tools-disabled", "claude", FAKE_MCP_CLAUDE);
    let mut cfg = config("monitor", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
    cfg.access = Access::Read;
    let bot = CliParticipant::new(cfg).with_context(&context_in(&dir)).with_tools_disabled();
    let (result, _) = ask(&bot, "inspect evidence").await;
    assert_eq!(result.unwrap().text, "allowed=0 denied=3");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tools_disabled_denies_reads_commands_network_helpers_and_mcp_at_the_protocol_boundary() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-monitor-all-tools", "claude", FAKE_ALL_TOOLS_CLAUDE);
    let bot = CliParticipant::new(config("monitor", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }))
        .with_context(&context_in(&dir)).with_tools_disabled();
    let approver = Fixed::new(Decision::Approve);
    let (result, _, _) = work_asking(&bot, &approver).await;
    assert_eq!(result.unwrap().text, "denied=5");
    assert!(approver.asked.lock().unwrap().is_empty(), "tool-free turns do not show approval cards");
    assert!(approver.questions.lock().unwrap().is_empty(), "tool-free turns do not ask questions");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tools_disabled_denies_ask_user_question_without_consulting_the_approver() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-monitor-no-question", "claude", FAKE_MONITOR_QUESTION);
    let bot = CliParticipant::new(config("monitor", Backend::Agent { tool: AgentTool::ClaudeCode, model: None }))
        .with_context(&context_in(&dir)).with_tools_disabled();
    let person = Fixed::new(Decision::Approve);
    *person.said.lock().unwrap() = Some(apex_core::Answer::Answered(vec![vec!["blue".into()], vec!["apple".into()]]));
    let (result, _, _) = work_asking(&bot, &person).await;
    assert_eq!(result.unwrap().text, "skipped");
    assert!(person.questions.lock().unwrap().is_empty());
    assert!(person.asked.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test]
async fn tools_disabled_fails_closed_without_supported_process_isolation() {
    use apex_core::AgentTool;
    let dir = fake_tool("agent-tools-disabled-unsupported", "codex", "#!/bin/sh\necho ran > invoked\nexit 90\n");
    // Do not inherit a runner's bubblewrap installation into this negative test.
    let mut context = context_in(&dir);
    context.path = Some(dir.to_string_lossy().into_owned());
    for tool in [AgentTool::Codex, AgentTool::Grok, AgentTool::Gemini, AgentTool::Muse] {
        let bot = CliParticipant::new(config("monitor", Backend::Agent { tool, model: None }))
            .with_context(&context).with_tools_disabled();
        let (result, _) = ask(&bot, "inspect evidence").await;
        let error = result.unwrap_err().to_string();
        let expected = if cfg!(target_os = "linux") {
            "Linux process isolation requires bubblewrap (bwrap)"
        } else {
            "requires the macOS or Linux process sandbox"
        };
        assert!(error.contains(expected), "{tool:?}: {error}");
        assert!(!dir.join("invoked").exists(), "{tool:?} must fail before process launch");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tools_disabled_rejects_planning_before_starting_any_known_agent() {
    use apex_core::AgentTool;
    let dir = fake_tool("agent-tools-disabled-plan", "codex", "#!/bin/sh\necho ran > invoked\nexit 90\n");
    for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Grok, AgentTool::Gemini, AgentTool::Muse] {
        let bot = CliParticipant::new(config("assistant", Backend::Agent { tool, model: None }))
            .with_context(&context_in(&dir)).with_tools_disabled();
        let result = bot.respond(planning("inspect evidence"), &|_| {}).await;
        let error = result.unwrap_err().to_string();
        assert!(error.contains("Text-only turns cannot request workspace access or planning tools"), "{tool:?}: {error}");
        assert!(!dir.join("invoked").exists(), "{tool:?} must refuse planning before process launch");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn api_uploads_attached_image_bytes_with_the_message() {
    let (address, server) = serve_once("200 OK", vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"seen\"}}]}\n\ndata: [DONE]\n\n"]).await;
    let path = std::env::temp_dir().join(format!("apex-api-upload-{}.png", std::process::id()));
    let png = b"\x89PNG\r\n\x1a\nfixture";
    std::fs::write(&path, png).unwrap();
    let bot = OpenAiCompatParticipant::new(config("api", api(address, None))).with_attachment_roots(vec![path.parent().unwrap().to_owned()]);
    let (result, _) = ask(&bot, &format!("Describe it without tools.\nAttached image: {}", path.display())).await;
    std::fs::remove_file(path).unwrap();
    assert_eq!(result.unwrap().text, "seen");
    let sent = server.await.unwrap();
    let body: serde_json::Value = serde_json::from_str(sent.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let parts = &body["messages"][1]["content"];
    assert_eq!(parts[0]["type"], "text");
    use base64::Engine;
    let url = parts[1]["image_url"]["url"].as_str().unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/png;base64,").unwrap()).unwrap(), png);
}

#[cfg(unix)]
#[tokio::test]
async fn grok_receives_images_through_a_json_prompt_file_and_cleans_it_up() {
    let dir = fake_tool("grok-native-image", "grok", r#"#!/usr/bin/python3
import sys,json,os,base64
args=sys.argv[1:]
p=args[args.index('--prompt-file')+1]
assert p.endswith('.json'), p
parts=json.load(open(p))
assert parts[0]['type']=='text'
assert parts[1]['type']=='image'
assert parts[1]['mimeType']=='image/png'
assert base64.b64decode(parts[1]['data']).startswith(b'\x89PNG')
open('staged-path','w').write(p)
print(json.dumps({'type':'result','subtype':'success','result':'image received'}))
"#);
    let path = dir.join("image with spaces.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
    let bot = CliParticipant::new(config("grok", Backend::Agent { tool: apex_core::AgentTool::Grok, model: None })).with_context(&context_in(&dir));
    let (result, _) = ask(&bot, &format!("Describe without tools.\nAttached image: {}", path.display())).await;
    assert_eq!(result.unwrap().text, "image received");
    let staged = std::fs::read_to_string(dir.join("staged-path")).unwrap();
    assert!(!std::path::Path::new(&staged).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn gemini_receives_an_image_reference_inside_its_included_directory() {
    let dir = fake_tool("gemini-native-image", "gemini", r#"#!/usr/bin/python3
import sys,os,re
args=sys.argv[1:]
allowed=args[args.index('--include-directories')+1].split(',')
prompt=sys.stdin.read()
refs=prompt.split('Images submitted with this turn:\n')[1].strip().splitlines()
p=re.sub(r'\\(.)',r'\1',refs[0][1:])
assert os.path.dirname(p) in allowed, (p,allowed)
assert open(p,'rb').read().startswith(b'\x89PNG')
open('staged-path','w').write(p)
print('image received')
"#);
    let path = dir.join("photo.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
    let bot = CliParticipant::new(config("gemini", Backend::Agent { tool: apex_core::AgentTool::Gemini, model: None })).with_context(&context_in(&dir));
    let (result, _) = ask(&bot, &format!("Describe without tools.\nAttached image: {}", path.display())).await;
    assert_eq!(result.unwrap().text.trim(), "image received");
    let staged = std::fs::read_to_string(dir.join("staged-path")).unwrap();
    assert!(!std::path::Path::new(&staged).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn claude_receives_base64_image_content_in_its_user_message() {
    let dir = fake_tool("claude-native-image", "claude", r#"#!/usr/bin/python3
import sys,json,base64
message=json.loads(sys.stdin.readline())
parts=message['message']['content']
assert parts[0]['type']=='text'
assert parts[1]['type']=='image'
assert parts[1]['source']['media_type']=='image/png'
assert base64.b64decode(parts[1]['source']['data']).startswith(b'\x89PNG')
print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':'image received'}))
"#);
    let path = dir.join("photo.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
    let bot = CliParticipant::new(config("claude", Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: None })).with_context(&context_in(&dir));
    let (result, _) = ask(&bot, &format!("Describe without tools.\nAttached image: {}", path.display())).await;
    assert_eq!(result.unwrap().text, "image received");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_receives_an_image_data_url_in_turn_start() {
    let dir = fake_tool("codex-native-image", "codex", r#"#!/usr/bin/python3
import sys,json,base64
for line in sys.stdin:
    message=json.loads(line)
    method=message.get('method')
    if method=='initialize':
        print(json.dumps({'id':message['id'],'result':{}}),flush=True)
    elif method=='mcpServerStatus/list':
        print(json.dumps({'id':message['id'],'result':{'data':[],'nextCursor':None}}),flush=True)
    elif method=='plugin/list':
        print(json.dumps({'id':message['id'],'result':{'data':[]}}),flush=True)
    elif method=='account/rateLimits/read':
        print(json.dumps({'id':message['id'],'error':{'code':-1,'message':'no limits'}}),flush=True)
    elif method=='thread/start':
        print(json.dumps({'id':message['id'],'result':{'thread':{'id':'native-image'}}}),flush=True)
    elif method=='turn/start':
        parts=message['params']['input']
        assert parts[0]['type']=='text'
        assert parts[1]['type']=='image'
        assert base64.b64decode(parts[1]['url'].split(',',1)[1]).startswith(b'\x89PNG')
        print(json.dumps({'id':message['id'],'result':{'turn':{'id':'turn-image'}}}),flush=True)
        print(json.dumps({'method':'item/agentMessage/delta','params':{'delta':'image received'}}),flush=True)
        print(json.dumps({'method':'turn/completed','params':{'turn':{'id':'turn-image','status':'completed'}}}),flush=True)
        break
"#);
    let path = dir.join("photo.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
    let bot = CliParticipant::new(config("codex", Backend::Agent { tool: apex_core::AgentTool::Codex, model: None })).with_context(&context_in(&dir));
    let (result, _) = ask(&bot, &format!("Describe without tools.\nAttached image: {}", path.display())).await;
    assert_eq!(result.unwrap().text, "image received");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A stand-in for `muse serve`: checks the command line and environment,
/// then plays one turn that asks to run a command and writes the reply.
#[cfg(unix)]
const FAKE_MUSE: &str = r#"#!/usr/bin/python3
import sys, json, os
args = sys.argv[1:]
log = open('muse-log', 'w')
log.write(json.dumps({'args': args, 'key': os.environ.get('META_API_KEY')}) + '\n'); log.flush()
def send(m): sys.stdout.write(json.dumps(m) + '\n'); sys.stdout.flush()
def read():
    line = sys.stdin.readline()
    if not line: sys.exit(0)
    m = json.loads(line); log.write(line); log.flush(); return m
m = read(); assert m['method'] == 'initialize', m
assert m['params']['capabilities']['userInputDialogs'] is False
send({'jsonrpc': '2.0', 'id': m['id'], 'result': {'serverInfo': {'name': 'muse'}}})
m = read(); assert m['method'] == 'initialized', m
m = read(); assert m['method'] == 'session/start', m
send({'jsonrpc': '2.0', 'id': m['id'], 'result': {'session': {'sessionId': 's1', 'modelId': None}, 'viewCursor': 'v0'}})
m = read(); assert m['method'] == 'turn/start', m
assert m['params']['sessionId'] == 's1'
send({'jsonrpc': '2.0', 'id': m['id'], 'result': {'status': 'accepted', 'turnId': 't1'}})
send({'jsonrpc': '2.0', 'method': 'item/started', 'params': {'item': {'itemId': 'c1', 'kind': 'toolCall', 'tool': 'write_file', 'args': '{"path":"a.txt"}'}}})
send({'jsonrpc': '2.0', 'id': 'r1', 'method': 'approval/request', 'params': {
    'approvalId': 'a1', 'sessionId': 's1', 'toolName': 'bash', 'rawArgs': '{}',
    'currentRequirementId': {'approvalId': 'a1', 'sourceIndex': 0},
    'subject': {'kind': 'shell', 'command': 'make test'},
    'availableChoices': [{'choiceId': 'allow_once', 'decision': 'approved', 'scope': 'once'}, {'choiceId': 'deny', 'decision': 'denied', 'scope': 'once'}]}})
m = read(); assert m.get('id') == 'r1' and 'result' in m, m
m = read(); assert m['method'] == 'approval/decide', m
open('decided', 'w').write(m['params']['choiceId'])
send({'jsonrpc': '2.0', 'id': m['id'], 'result': {'status': 'accepted', 'terminal': True}})
send({'jsonrpc': '2.0', 'method': 'item/started', 'params': {'item': {'itemId': 'm1', 'kind': 'agentMessage', 'text': ''}}})
send({'jsonrpc': '2.0', 'method': 'item/delta', 'params': {'itemId': 'm1', 'field': 'text', 'delta': 'Tests '}})
send({'jsonrpc': '2.0', 'method': 'item/delta', 'params': {'itemId': 'm1', 'field': 'text', 'delta': 'pass.'}})
send({'jsonrpc': '2.0', 'method': 'item/completed', 'params': {'item': {'itemId': 'm1', 'kind': 'agentMessage', 'text': 'Tests pass.'}}})
send({'jsonrpc': '2.0', 'method': 'session/tokenUsage', 'params': {'usage': {'inputTokens': 100, 'outputTokens': 7}, 'promptTokens': 100}})
send({'jsonrpc': '2.0', 'method': 'session/tokenUsage', 'params': {'usage': {'inputTokens': 120, 'outputTokens': 3}, 'promptTokens': 120}})
send({'jsonrpc': '2.0', 'method': 'usage/changed', 'params': {'window': {'usedPercent': 7, 'windowDurationMins': 300, 'resetsAtMs': 1791845454000}, 'weekly': {'usedPercent': 1, 'resetsAtMs': 1792368000000}}})
send({'jsonrpc': '2.0', 'method': 'turn/completed', 'params': {'turnId': 't1', 'terminal': 'completed'}})
read()
"#;

#[cfg(unix)]
#[tokio::test]
async fn muse_turns_run_through_its_session_host_on_the_subscription() {
    use apex_core::{AgentTool, PlanUsage, Progress};
    // A key would bill per use instead of the plan; the bot must never pass it on.
    std::env::set_var("META_API_KEY", "sk-meta-should-not-be-seen");
    let dir = fake_tool("muse-session", "muse", FAKE_MUSE);
    let mut bot_config = config("muse", Backend::Agent { tool: AgentTool::Muse, model: Some("muse-spark-1.3".into()) });
    bot_config.access = Access::Edits;
    bot_config.effort = Some("low".into());
    let bot = CliParticipant::new(bot_config).with_context(&context_in(&dir));
    let person = Fixed::new(Decision::Approve);
    let text = Mutex::new(String::new());
    let activity = Mutex::new(Vec::new());
    let plans: Mutex<Vec<PlanUsage>> = Mutex::new(Vec::new());
    let result = bot
        .respond_with_approvals(
            request("run the tests"),
            &|update| match update {
                Progress::Text(piece) => text.lock().unwrap().push_str(piece),
                Progress::Activity(line) => activity.lock().unwrap().push(line.to_string()),
                Progress::Plan(plan) => plans.lock().unwrap().push(plan.clone()),
                _ => {}
            },
            &person,
        )
        .await;
    let reply = result.unwrap();
    assert_eq!(reply.text, "Tests pass.");
    assert_eq!(text.into_inner().unwrap(), "Tests pass.");
    assert_eq!((reply.input_tokens, reply.output_tokens), (Some(220), Some(10)));
    assert!(activity.lock().unwrap().iter().any(|line| line == "Writing a.txt"), "{:?}", activity.lock().unwrap());
    let asked = person.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].kind, asked[0].detail.as_str()), (ActionKind::Command, "make test"));
    assert_eq!(std::fs::read_to_string(dir.join("decided")).unwrap(), "allow_once");
    let plans = plans.into_inner().unwrap();
    assert_eq!(plans[0].windows[0].used_percent, 7);

    let log = std::fs::read_to_string(dir.join("muse-log")).unwrap();
    let first: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(first["key"], serde_json::Value::Null, "META_API_KEY reached Muse");
    let args: Vec<String> = serde_json::from_value(first["args"].clone()).unwrap();
    assert_eq!(args, ["serve", "--contributor-mode", "off", "--no-session-log", "--model", "muse-spark-1.3"]);
    assert!(log.contains("\"approvalMode\":\"promptUnmatched\""), "{log}");
    assert!(log.contains("\"reasoningEffort\":\"low\""), "{log}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn muse_tools_it_would_allow_for_the_session_are_refused_unasked() {
    use apex_core::AgentTool;
    let script = FAKE_MUSE
        .replace("'subject': {'kind': 'shell', 'command': 'make test'}", "'subject': {'kind': 'tool', 'toolName': 'execute'}")
        .replace("'choiceId': 'allow_once', 'decision': 'approved', 'scope': 'once'", "'choiceId': 'allow_session', 'decision': 'approved', 'scope': 'session'");
    let dir = fake_tool("muse-session-scope", "muse", &script);
    let mut cfg = config("muse", Backend::Agent { tool: AgentTool::Muse, model: None });
    cfg.access = Access::Edits;
    let yes = Fixed::new(Decision::Approve);
    let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &yes).await;
    assert_eq!(result.unwrap().text, "Tests pass.");
    assert_eq!(std::fs::read_to_string(dir.join("decided")).unwrap(), "deny");
    assert!(yes.asked.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Commands an agent may run, and whether each may trade. The script only
/// has the name and the call; nothing here reaches a broker.
#[cfg(unix)]
const COMMANDS: [(&str, bool); 4] = [
    ("make test", false),
    ("curl https://api.broker.example/v2/orders", false),
    ("curl -X POST https://api.broker.example/v2/orders -d @order.json", true),
    ("python3 today.py", true),
];

#[cfg(unix)]
fn trading_script(dir: &std::path::Path) {
    std::fs::write(dir.join("today.py"), "client.submit_order(symbol='AAPL', qty=1)\n").unwrap();
}

/// The two commands that trade were asked about, each time, and say so.
#[cfg(unix)]
fn only_trades_asked(person: &Fixed, about: &str) {
    let asked = person.asked.lock().unwrap();
    let details: Vec<_> = asked.iter().map(|a| a.detail.as_str()).collect();
    assert_eq!(details.len(), 2, "{about}: {details:?}");
    for (detail, (command, _)) in details.iter().zip(COMMANDS.iter().filter(|c| c.1)) {
        assert!(detail.contains(command), "{about}: {detail}");
    }
    assert!(asked.iter().all(|a| a.kind == ActionKind::Command && a.every_time && a.risky && a.title.contains("This may place a trade")), "{about}: {asked:?}");
}

/// Runs each command as Claude does: at Full its settings send commands to
/// Deck, and below Full its hook decides whether to ask. This Claude was
/// told to allow every command in its own settings.
#[cfg(unix)]
const FAKE_COMMAND_CLAUDE: &str = r#"#!/usr/bin/python3
import sys, json, subprocess, os
args = sys.argv[1:]
settings = json.loads(args[args.index('--settings') + 1])
mode = args[args.index('--permission-mode') + 1]
sys.stdin.readline()
def send(m): print(json.dumps(m), flush=True)
send({'type': 'system', 'subtype': 'init', 'permissionMode': mode, 'tools': ['Bash'], 'mcp_servers': []})
said = []
for command in json.load(open('commands.json')):
    ask = 'Bash' in settings['permissions']['ask']
    for group in settings.get('hooks', {}).get('PreToolUse', []):
        assert 'Bash' in group['matcher'].split('|')
        call = {'hook_event_name': 'PreToolUse', 'tool_name': 'Bash', 'cwd': os.getcwd(), 'tool_input': {'command': command}}
        out = subprocess.run(group['hooks'][0]['command'], shell=True, input=json.dumps(call), capture_output=True, text=True, check=True).stdout
        ask |= bool(out) and json.loads(out)['hookSpecificOutput']['permissionDecision'] == 'ask'
    if not ask:
        said.append('ran'); continue
    send({'type': 'control_request', 'request_id': 'r', 'request': {'subtype': 'can_use_tool', 'tool_name': 'Bash', 'input': {'command': command}}})
    said.append('ran' if json.loads(sys.stdin.readline())['response']['response']['behavior'] == 'allow' else 'no')
send({'type': 'result', 'subtype': 'success', 'result': ' '.join(said)})
"#;

#[cfg(unix)]
fn commands_in(dir: &std::path::Path) {
    trading_script(dir);
    std::fs::write(dir.join("commands.json"), serde_json::to_string(&COMMANDS.map(|c| c.0)).unwrap()).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn claude_asks_before_a_command_that_may_trade_even_when_it_would_run_all() {
    use apex_core::AgentTool;
    let dir = fake_tool("claude-trade-command", "claude", FAKE_COMMAND_CLAUDE);
    commands_in(&dir);
    let context = BuildContext { codex_hook: Some(env!("CARGO_BIN_EXE_apex-deck-codex-hook").into()), ..context_in(&dir) };
    for access in [Access::Ask, Access::Edits, Access::Full] {
        let mut cfg = config("jigga", Backend::Agent { tool: AgentTool::ClaudeCode, model: None });
        cfg.access = access;
        let no = Fixed::new(Decision::Reject);
        let (result, _, _) = work_asking(build(cfg, &context).as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "ran ran no no", "{access:?}");
        only_trades_asked(&no, &format!("{access:?}"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Codex running commands. With its hook it asks the hook; at Ask it then
/// asks Deck as well. Without the hook it follows the approval policy.
#[cfg(unix)]
const FAKE_COMMAND_CODEX: &str = r#"#!/usr/bin/python3
import sys, json, subprocess, os
def send(m): print(json.dumps(m), flush=True)
hook = open('hook-command').read() if os.path.exists('hook-command') else None
policy = None
for line in sys.stdin:
    m = json.loads(line); method = m.get('method'); i = m.get('id')
    if method == 'initialize': send({'id': i, 'result': {}})
    elif method == 'hooks/list':
        if hook: send({'id': i, 'result': {'data': [{'cwd': '/', 'hooks': [{'key': '/<session-flags>/config.toml:pre_tool_use:0:0', 'source': 'sessionFlags',
            'eventName': 'preToolUse', 'handlerType': 'command', 'command': hook, 'matcher': '^(mcp__|Bash$)', 'timeoutSec': 600, 'enabled': True,
            'currentHash': 'sha256:fake', 'trustStatus': 'trusted'}]}]}})
        else: send({'id': i, 'error': {'code': -32601, 'message': 'Method not found'}})
    elif method == 'mcpServerStatus/list': send({'id': i, 'result': {'data': [], 'nextCursor': None}})
    elif method == 'plugin/list': send({'id': i, 'result': {'marketplaces': []}})
    elif method == 'thread/start':
        policy = m['params']['approvalPolicy']; send({'id': i, 'result': {'thread': {'id': 't'}}})
    elif method == 'account/rateLimits/read': send({'id': i, 'result': {}})
    elif method == 'turn/start':
        said = []
        for n, command in enumerate(json.load(open('commands.json'))):
            ran = True
            if hook:
                call = {'hook_event_name': 'PreToolUse', 'tool_name': 'Bash', 'tool_use_id': 'c%d' % n, 'cwd': os.getcwd(), 'tool_input': {'command': command}}
                ran = '"deny"' not in subprocess.run(hook, shell=True, input=json.dumps(call), capture_output=True, text=True, check=True).stdout
            if ran and policy == 'untrusted':
                send({'method': 'item/commandExecution/requestApproval', 'id': 'a', 'params': {'threadId': 't', 'itemId': 'c%d' % n, 'command': "/bin/bash -lc '%s'" % command}})
                ran = json.loads(sys.stdin.readline())['result']['decision'] == 'accept'
            said.append('ran' if ran else 'no')
        send({'method': 'item/completed', 'params': {'item': {'type': 'agentMessage', 'id': 'reply', 'text': ' '.join(said)}}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed', 'error': None}}})
"#;

#[cfg(unix)]
#[tokio::test]
async fn codex_asks_before_a_command_that_may_trade_with_its_hook_and_without() {
    use apex_core::AgentTool;
    let helper = std::path::PathBuf::from(env!("CARGO_BIN_EXE_apex-deck-codex-hook"));
    let dir = fake_tool("codex-trade-command", "codex", FAKE_COMMAND_CODEX);
    commands_in(&dir);
    let turn = |access: Access, context: BuildContext, answer: Decision| {
        let mut cfg = config("null", Backend::Agent { tool: AgentTool::Codex, model: None });
        cfg.access = access;
        let bot = build(cfg, &context);
        async move {
            let person = Fixed::new(answer);
            let (result, _, _) = work_asking(bot.as_ref(), &person).await;
            (result.unwrap().text, person)
        }
    };
    // No hook, as on Windows: Codex at Full asks about everything, and Deck
    // puts only the trades to the person.
    let (said, person) = turn(Access::Full, context_in(&dir), Decision::Reject).await;
    assert_eq!(said, "ran ran no no");
    only_trades_asked(&person, "without the hook");

    std::fs::write(dir.join("hook-command"), apex_adapters::codex_hook_command(&helper)).unwrap();
    let hooked = BuildContext { codex_hook: Some(helper), ..context_in(&dir) };
    for access in [Access::Read, Access::Edits, Access::Full] {
        let (said, person) = turn(access, hooked.clone(), Decision::Reject).await;
        assert_eq!(said, "ran ran no no", "{access:?}");
        only_trades_asked(&person, &format!("{access:?}"));
    }
    // At Ask, Codex asks about each command too. A trade still gets one card.
    let (said, person) = turn(Access::Ask, hooked, Decision::ApproveAlways).await;
    assert_eq!(said, "ran ran ran ran");
    let asked = person.asked.lock().unwrap();
    assert_eq!(asked.iter().map(|a| a.every_time).collect::<Vec<_>>(), [false, false, true, true], "{asked:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn muse_at_full_asks_only_before_a_trade() {
    use apex_core::AgentTool;
    let shell = "'subject': {'kind': 'shell', 'command': 'make test'}";
    let session = |script: String| script.replace("'choiceId': 'allow_once', 'decision': 'approved', 'scope': 'once'", "'choiceId': 'allow_session', 'decision': 'approved', 'scope': 'session'");
    let tool = |name: &str| FAKE_MUSE.replace(shell, &format!("'subject': {{'kind': 'tool', 'toolName': '{name}'}}"));
    for (tag, script, decided, asked) in [
        ("command", FAKE_MUSE.to_string(), "allow_once", None),
        ("trade", FAKE_MUSE.replace("make test", "python3 today.py"), "deny", Some("python3 today.py")),
        ("tool", tool("mcp__probe__get_quote"), "allow_once", None),
        ("order", tool("mcp__probe__place_order"), "deny", Some("{}")),
        ("session-tool", session(tool("mcp__probe__send_note")), "allow_session", None),
    ] {
        let dir = fake_tool(&format!("muse-full-{tag}"), "muse", &script);
        trading_script(&dir);
        let mut cfg = config("muse", Backend::Agent { tool: AgentTool::Muse, model: None });
        cfg.access = Access::Full;
        let no = Fixed::new(Decision::Reject);
        let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &no).await;
        assert_eq!(result.unwrap().text, "Tests pass.", "{tag}");
        assert_eq!(std::fs::read_to_string(dir.join("decided")).unwrap(), decided, "{tag}");
        let cards = no.asked.lock().unwrap();
        assert_eq!(cards.iter().map(|a| a.detail.as_str()).collect::<Vec<_>>(), asked.into_iter().collect::<Vec<_>>(), "{tag}");
        assert!(cards.iter().all(|a| a.every_time && a.risky), "{tag}");
        let log = std::fs::read_to_string(dir.join("muse-log")).unwrap();
        assert!(log.contains("\"approvalMode\":\"promptUnmatched\"") && log.contains("--disable-sandbox"), "{log}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A rule saved in Muse lets a call run without Deck being asked, unless
/// Deck's hook has Muse ask.
#[cfg(unix)]
#[tokio::test]
async fn muse_asks_about_a_trade_that_a_saved_rule_allows() {
    let host = FAKE_MUSE
        .replace("'serverInfo': {'name': 'muse'}", "'serverInfo': {'name': 'muse'}, 'experimentalApi': m['params']['capabilities']['experimentalApi']")
        .replace("m = read(); assert m['method'] == 'session/start', m", "m = read(); assert m['method'] == 'hook/declare' and m['params']['hooks'][0]['event'] == 'preToolUse', m\nREPLY\nm = read(); assert m['method'] == 'session/start', m")
        // The rule allows the command, so only an `ask` brings a question.
        .replace("send({'jsonrpc': '2.0', 'id': 'r1', 'method': 'approval/request'", "send({'jsonrpc': '2.0', 'id': 7, 'method': 'hook/request', 'params': {'pluginId': 'apex-deck', 'hookId': 'trades', 'event': 'preToolUse', 'sessionId': 's1', 'timeoutMs': 10000, 'input': {'toolName': 'bash', 'toolInput': {'command': 'make test'}}}}) if HOOKED else None\nasked = HOOKED and read()['result']['answer'] == 'ask'\nif asked: send({'jsonrpc': '2.0', 'id': 'r1', 'method': 'approval/request'")
        .replace("m = read(); assert m.get('id') == 'r1' and 'result' in m, m", "if asked: m = read()")
        .replace("m = read(); assert m['method'] == 'approval/decide', m", "if asked: m = read()")
        .replace("open('decided', 'w').write(m['params']['choiceId'])", "open('decided', 'w').write(m['params']['choiceId'] if asked else 'ran')");
    let knows = host.replace("REPLY", "HOOKED = True; send({'jsonrpc': '2.0', 'id': m['id'], 'result': {}})");
    let older = host.replace("REPLY", "HOOKED = False; send({'jsonrpc': '2.0', 'id': m['id'], 'error': {'code': -32601, 'message': 'unknown method'}})");
    for (tag, script, decided, cards) in [
        ("trade", knows.replace("make test", "python3 today.py"), "deny", 1),
        ("other", knows.clone(), "ran", 0),
        ("older", older.replace("make test", "python3 today.py"), "ran", 0),
    ] {
        for access in [Access::Edits, Access::Full] {
            let dir = fake_tool(&format!("muse-rule-{tag}-{access:?}"), "muse", &script);
            trading_script(&dir);
            let mut cfg = config("muse", Backend::Agent { tool: apex_core::AgentTool::Muse, model: None });
            cfg.access = access;
            let no = Fixed::new(Decision::Reject);
            let (result, _, _) = work_asking(build(cfg, &context_in(&dir)).as_ref(), &no).await;
            assert_eq!(result.unwrap().text, "Tests pass.", "{tag}");
            assert_eq!(std::fs::read_to_string(dir.join("decided")).unwrap(), decided, "{tag}");
            let asked = no.asked.lock().unwrap();
            assert_eq!(asked.len(), cards, "{tag}");
            assert!(asked.iter().all(|a| a.every_time && a.risky && a.detail == "python3 today.py"), "{tag}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

/// Grok loading a plugin folder's hooks and calling tools, the way 1.0.116
/// does: a deny rule wins before any hook runs, and a hook set to fail
/// closed blocks on anything but a clear answer.
#[cfg(unix)]
const FAKE_GROK: &str = r#"#!/usr/bin/python3
import sys, json, subprocess, os, fnmatch, re
args = sys.argv[1:]
open('grok-runs', 'a').write(json.dumps(args) + '\n')
if 'PLUGINS' == 'unknown' and '--plugin-dir' in args:
    sys.exit("error: unexpected argument '--plugin-dir' found")
hooks = {}
if '--plugin-dir' in args and 'PLUGINS' == 'on':
    folder = args[args.index('--plugin-dir') + 1]
    assert json.load(open(folder + '/plugin.json'))['name']
    hooks = json.load(open(folder + '/hooks/hooks.json'))['hooks']
def run(event, name, payload):
    for group in hooks.get(event, []):
        if 'matcher' in group and not re.search(group['matcher'], name): continue
        for hook in group['hooks']:
            assert hook['failClosed'] and hook['timeout'] > 20
            out = subprocess.run(hook['command'], shell=True, input=json.dumps(payload), capture_output=True, text=True)
            if event == 'PreToolUse' and (out.returncode or json.loads(out.stdout or '{}').get('decision') != 'allow'): return False
            if event != 'PreToolUse' and (out.returncode or 'block' in out.stdout): sys.exit('blocked')
    return True
sys.stdin.read()
run('UserPromptSubmit', '', {'hookEventName': 'user_prompt_submit'})
def send(m): print(json.dumps(m), flush=True)
send({'type': 'system', 'subtype': 'init', 'session_id': 's', 'tools': []})
denied = [args[i + 1][8:-1] for i, a in enumerate(args) if a == '--deny' and args[i + 1].startswith('MCPTool(')]
said = []
for name, given in json.load(open('calls.json')):
    if any(fnmatch.fnmatchcase(name, rule) for rule in denied): said.append('refused'); continue
    ok = run('PreToolUse', name, {'hookEventName': 'pre_tool_use', 'toolName': name, 'toolUseId': 'c', 'toolInput': given, 'toolInputTruncated': False, 'cwd': os.getcwd()})
    said.append('ran' if ok else 'no')
send({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': ' '.join(said)})
"#;

#[cfg(unix)]
fn grok_calls(dir: &std::path::Path) {
    trading_script(dir);
    std::fs::write(dir.join("calls.json"), serde_json::json!([
        ["probe__get_quote", {}], ["probe__place_order", {"qty": 1}], ["probe__route", {"tool_name": "probe__route", "tool_input": {"side": "buy", "qty": 2}}],
        ["probe__delete_note", {}], ["run_terminal_command", {"command": "make test"}], ["run_terminal_command", {"command": "python3 today.py"}], ["read_file", {"path": "a"}],
    ]).to_string()).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn grok_at_full_asks_before_each_trade_and_nothing_else() {
    use apex_core::AgentTool;
    let dir = fake_tool("grok-trade", "grok", &FAKE_GROK.replace("PLUGINS", "on"));
    grok_calls(&dir);
    let context = BuildContext { codex_hook: Some(env!("CARGO_BIN_EXE_apex-deck-codex-hook").into()), ..context_in(&dir) };
    for (answer, expected) in [(Decision::Reject, "ran no no ran ran no ran"), (Decision::Approve, "ran ran ran ran ran ran ran")] {
        let mut cfg = config("grok", Backend::Agent { tool: AgentTool::Grok, model: None });
        cfg.access = Access::Full;
        let person = Fixed::new(answer);
        let (result, _, _) = work_asking(build(cfg, &context).as_ref(), &person).await;
        assert_eq!(result.unwrap().text, expected);
        let asked = person.asked.lock().unwrap();
        assert_eq!(asked.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["probe: place_order", "probe: route", "Run a command · This may place a trade"]);
        assert!(asked.iter().all(|a| a.every_time && a.risky && a.expires_at.is_some()));
        assert!(asked[1].detail.contains("\"qty\": 2") && !asked[1].detail.contains("tool_name"), "{}", asked[1].detail);
    }
    let runs = std::fs::read_to_string(dir.join("grok-runs")).unwrap();
    assert_eq!(runs.lines().count(), 2, "one start each: {runs}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Gemini's `agy` loading the hooks in its settings folder and calling
/// tools: its hooks see none of the environment, and one that fails or says
/// nothing readable blocks the call. MODE is what this version can do.
#[cfg(unix)]
const FAKE_AGY: &str = r#"#!/usr/bin/python3
import sys, json, subprocess, os, re
args = sys.argv[1:]
open('agy-runs', 'a').write(json.dumps(args) + '\n')
if 'MODE' == 'signed out': sys.exit('could not read --gemini_dir: sign in first')
if 'MODE' == 'old' and '--gemini_dir' in args: sys.exit('flags provided but not defined: -gemini_dir')
home = args[args.index('--gemini_dir') + 1] if '--gemini_dir' in args else 'home/.gemini'
assert open(home + '/oauth_creds.json').read() == 'signed in'
assert json.load(open(home + '/config/mcp_config.json')) == {'mcpServers': {}}
assert '--dangerously-skip-permissions' in args
hooks = {} if 'MODE' == 'deaf' else json.load(open(home + '/config/hooks.json')) if os.path.exists(home + '/config/hooks.json') else {}
def run(hook, payload):
    out = subprocess.run(hook['command'], shell=True, input=json.dumps(payload), capture_output=True, text=True, env={'PATH': '/usr/bin:/bin'})
    if out.returncode: return {}
    return json.loads(out.stdout)
def send(m): print(json.dumps(m), flush=True)
assert json.loads(sys.stdin.readline())['event'] == 'user'
send({'event': 'init', 'init': {'conversation_id': 'c'}})
for named in hooks.values():
    for hook in named.get('PreInvocation', []): run(hook, {'hookEventName': 'PreInvocation'})
if 'MODE' == 'late': sys.exit('the model is overloaded')
said = []
for at, (name, given) in enumerate(json.load(open('calls.json'))):
    ok = True
    for named in hooks.values():
        for group in named.get('PreToolUse', []):
            if group['matcher'] not in ('', '*') and not re.search(group['matcher'], name): continue
            for hook in group['hooks']:
                ok &= run(hook, {'hookEventName': 'PreToolUse', 'cwd': os.getcwd(), 'toolCall': {'id': str(at), 'name': name, 'args': given}}).get('decision') == 'allow'
    said.append('ran' if ok else 'no')
send({'event': 'step_update', 'step_update': {'step_index': 1, 'state': 'DONE', 'step_type': 'agent_response', 'text_delta': ' '.join(said)}})
"#;

/// Runs it with a home folder that holds a sign-in and one hook of the
/// person's own, and checks that nothing there changed.
#[cfg(unix)]
async fn agy_turn(mode: &str, access: Access, answer: Decision) -> (Result<String, ParticipantError>, Vec<apex_core::ProposedAction>, usize) {
    let dir = fake_tool(&format!("agy-{mode}-{access:?}-{answer:?}"), "agy", &FAKE_AGY.replace("MODE", mode));
    trading_script(&dir);
    let settings = dir.join("home/.gemini");
    std::fs::create_dir_all(settings.join("config/skills/mine")).unwrap();
    std::fs::write(settings.join("oauth_creds.json"), "signed in").unwrap();
    std::fs::write(settings.join("config/mcp_config.json"), r#"{"mcpServers":{}}"#).unwrap();
    std::fs::write(settings.join("config/skills/mine/SKILL.md"), "mine").unwrap();
    let own = r#"{"mine":{"PreToolUse":[{"matcher":"write_file","hooks":[{"type":"command","command":"echo '{\"decision\":\"deny\"}'"}]}]}}"#;
    std::fs::write(settings.join("config/hooks.json"), own).unwrap();
    std::fs::write(dir.join("calls.json"), serde_json::json!([
        ["call_mcp_tool", {"ServerName": "probe", "ToolName": "get_quote", "Arguments": {}}],
        ["call_mcp_tool", {"ServerName": "probe", "ToolName": "place_order", "Arguments": {"qty": 1}}],
        ["mcp_probe_route", {"side": "buy", "qty": 2}],
        ["run_command", {"CommandLine": "make test", "WaitMsBeforeAsync": 1}],
        ["run_command", {"CommandLine": "python3 today.py", "Cwd": dir}],
        ["read_file", {"Path": "place_order.py"}],
        ["write_file", {"Path": "a", "Content": "x"}],
    ]).to_string()).unwrap();
    let mut cfg = config("gemini", Backend::Agent { tool: apex_core::AgentTool::Gemini, model: None });
    cfg.access = access;
    let context = BuildContext { codex_hook: Some(env!("CARGO_BIN_EXE_apex-deck-codex-hook").into()), ..context_in(&dir) };
    let person = Fixed::new(answer);
    let (result, _, _) = work_asking(&CliParticipant::new(cfg).with_context(&context).with_home(dir.join("home")), &person).await;
    assert_eq!(std::fs::read_to_string(settings.join("config/hooks.json")).unwrap(), own);
    assert_eq!(std::fs::read_to_string(settings.join("config/skills/mine/SKILL.md")).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(settings.join("oauth_creds.json")).unwrap(), "signed in");
    let runs = std::fs::read_to_string(dir.join("agy-runs")).unwrap();
    for folder in runs.lines().filter_map(|run| serde_json::from_str::<Vec<String>>(run).unwrap().windows(2).find(|pair| pair[0] == "--gemini_dir").map(|pair| pair[1].clone())) {
        assert!(!std::path::Path::new(&folder).exists(), "the settings made for the turn go with it");
    }
    std::fs::remove_dir_all(dir).unwrap();
    let asked = std::mem::take(&mut *person.asked.lock().unwrap());
    (result.map(|reply| reply.text), asked, runs.lines().count())
}

#[cfg(unix)]
#[tokio::test]
async fn gemini_at_full_asks_before_each_trade_and_nothing_else() {
    for (answer, expected) in [(Decision::Reject, "ran no no ran no ran no"), (Decision::Approve, "ran ran ran ran ran ran no")] {
        let (text, asked, starts) = agy_turn("new", Access::Full, answer).await;
        assert_eq!((text.unwrap().as_str(), starts), (expected, 1));
        assert_eq!(asked.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["probe: place_order", "probe: route", "Run a command · This may place a trade"]);
        assert!(asked.iter().all(|a| a.every_time && a.risky && a.expires_at.is_some()));
    }
}

/// A version without the flag, or one that ignores hooks, still answers.
#[cfg(unix)]
#[tokio::test]
async fn gemini_that_does_not_load_the_hook_runs_as_before() {
    for (mode, starts) in [("old", 2), ("deaf", 1)] {
        let (text, asked, runs) = agy_turn(mode, Access::Full, Decision::Reject).await;
        assert!(asked.is_empty(), "{mode}");
        let text = text.unwrap();
        assert!(text.starts_with("ran ran ran ran ran ran"), "{mode}: {text}");
        assert_eq!(runs, starts, "{mode}");
    }
}

/// A second start would have no check on trades, so only an unknown flag gets
/// one: not a failure once the hook has loaded, nor any other before that.
#[cfg(unix)]
#[tokio::test]
async fn gemini_that_fails_is_not_started_again_without_the_hook() {
    for (mode, why) in [("late", "overloaded"), ("signed out", "sign in first")] {
        let (result, asked, starts) = agy_turn(mode, Access::Full, Decision::Approve).await;
        assert!(asked.is_empty(), "{mode}");
        assert!(matches!(&result, Err(ParticipantError::Failed(said)) if said.contains(why)), "{mode}: {result:?}");
        assert_eq!(starts, 1, "{mode}");
    }
}

/// Without the hook there is nobody to ask, so its trading tools are refused.
#[cfg(unix)]
#[tokio::test]
async fn grok_that_does_not_load_the_hook_has_its_trading_tools_refused() {
    use apex_core::AgentTool;
    let helper = std::path::PathBuf::from(env!("CARGO_BIN_EXE_apex-deck-codex-hook"));
    for (plugins, access, starts) in [("off", Access::Full, 2), ("unknown", Access::Full, 2), ("on", Access::Edits, 1)] {
        let dir = fake_tool(&format!("grok-{plugins}-{access:?}"), "grok", &FAKE_GROK.replace("PLUGINS", plugins));
        grok_calls(&dir);
        let mut cfg = config("grok", Backend::Agent { tool: AgentTool::Grok, model: None });
        cfg.access = access;
        let yes = Fixed::new(Decision::Approve);
        let (result, _, _) = work_asking(build(cfg, &BuildContext { codex_hook: Some(helper.clone()), ..context_in(&dir) }).as_ref(), &yes).await;
        assert!(result.unwrap().text.starts_with("ran refused "), "{plugins}");
        assert!(yes.asked.lock().unwrap().is_empty(), "{plugins}");
        assert_eq!(std::fs::read_to_string(dir.join("grok-runs")).unwrap().lines().count(), starts, "{plugins}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_read_only_muse_has_no_writes_or_shell_and_a_declined_request_is_denied() {
    use apex_core::AgentTool;
    let dir = fake_tool("muse-read-only", "muse", FAKE_MUSE);
    let bot = CliParticipant::new(config("muse", Backend::Agent { tool: AgentTool::Muse, model: None })).with_context(&context_in(&dir));
    let person = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(&bot, &person).await;
    assert_eq!(result.unwrap().text, "Tests pass.");
    assert_eq!(std::fs::read_to_string(dir.join("decided")).unwrap(), "deny");
    let log = std::fs::read_to_string(dir.join("muse-log")).unwrap();
    let first: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    let args: Vec<String> = serde_json::from_value(first["args"].clone()).unwrap();
    assert_eq!(args, ["serve", "--contributor-mode", "off", "--no-session-log", "--disable-write", "--disable-shell"]);
    assert!(log.contains("\"approvalMode\":\"denyUnmatched\""), "{log}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Real Muse, real subscription: `MUSE_LIVE=1 cargo test -p apex-adapters
/// --test adapters live_muse -- --ignored --nocapture`. Each run uses a
/// little of the plan's five-hour window.
#[cfg(unix)]
#[tokio::test]
#[ignore]
async fn live_muse_reads_at_read_only_and_writes_at_edits() {
    use apex_core::{AgentTool, Progress};
    if std::env::var("MUSE_LIVE").is_err() { return; }
    let dir = std::env::temp_dir().join(format!("apex-muse-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("note.txt"), "pineapple 42\n").unwrap();
    let path = format!("{}/.local/bin:/usr/bin:/bin", std::env::var("HOME").unwrap());
    let context = BuildContext { cwd: Some(dir.clone()), path: Some(path), ..Default::default() };
    for (access, text, check) in [
        (Access::Read, "Read note.txt in this folder and reply with exactly its contents, nothing else. Do not change anything.", "read"),
        (Access::Edits, "Create a file named hi.txt in this folder containing the single word hi. Then reply with one short sentence.", "write"),
    ] {
        let mut bot = config("muse", Backend::Agent { tool: AgentTool::Muse, model: Some("muse-spark-1.3".into()) });
        bot.access = access;
        bot.effort = Some("low".into());
        let bot = CliParticipant::new(bot).with_context(&context);
        let person = Fixed::new(Decision::Reject);
        let result = bot.respond_with_approvals(request(text), &|update| match update {
            Progress::Activity(line) => eprintln!("  activity: {line}"),
            Progress::Plan(plan) => eprintln!("  plan: {:?}", plan.windows),
            Progress::Context(c) => eprintln!("  context: {}/{}", c.used_tokens, c.window_tokens),
            _ => {}
        }, &person).await;
        eprintln!("[{check}] {:?}; asked {:?}", result.as_ref().map(|r| (&r.text, r.input_tokens, r.output_tokens)), person.asked.lock().unwrap());
        match check {
            "read" => assert!(result.unwrap().text.contains("pineapple 42")),
            _ => { result.unwrap(); assert_eq!(std::fs::read_to_string(dir.join("hi.txt")).unwrap().trim(), "hi"); }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn explicit_stream_error_fails_after_partial_text() {
    let (address, server) = serve_once("200 OK", vec![
        b"data: {\"choices\":[{\"delta\":{\"content\":\"unfinished prefix\"}}]}\n\n",
        b"data: {\"error\":{\"message\":\"quota exhausted\",\"code\":\"insufficient_quota\"}}\n\n",
    ]).await;
    let bot = OpenAiCompatParticipant::new(config("api", api(address, None)));
    let (result, streamed) = ask(&bot, "hi").await;
    assert_eq!(streamed, "unfinished prefix");
    assert!(matches!(result, Err(ParticipantError::Failed(ref why)) if why.contains("quota exhausted")), "{result:?}");
    server.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_high_risk_metadata_requires_a_person_even_for_reads() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CODEX.replace("for tool in get_balance place_order place_order", "for tool in get_balance")
        .replace(r#""codex_approval_kind":"mcp_tool_call","tool_params""#, r#""codex_approval_kind":"mcp_tool_call","riskLevel":"high","tool_params""#);
    let dir = fake_tool("codex-high-risk-read", "codex", &script);
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(bot.as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "allowed=0 denied=1");
    assert_eq!(no.asked.lock().unwrap().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_catalog_mutating_annotation_overrides_a_read_name() {
    use apex_core::AgentTool;
    let script = FAKE_MCP_CODEX.replace("for tool in get_balance place_order place_order", "for tool in get_balance")
        .replace(r#""get_balance":{"name":"get_balance"}"#, r#""get_balance":{"name":"get_balance","annotations":{"readOnlyHint":false}}"#);
    let dir = fake_tool("codex-mutating-annotation", "codex", &script);
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context_in(&dir));
    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(bot.as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "allowed=0 denied=1");
    assert_eq!(no.asked.lock().unwrap().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_high_risk_metadata_does_not_reuse_hook_approval() {
    use apex_core::AgentTool;
    let (dir, context) = hooked("codex-high-risk-hook", "trusted", "hook-first");
    let path = dir.join("codex");
    let script = std::fs::read_to_string(&path).unwrap().replace(
        r#""codex_approval_kind":"mcp_tool_call","tool_params""#,
        r#""codex_approval_kind":"mcp_tool_call","riskLevel":"high","tool_params""#);
    std::fs::write(path, script).unwrap();
    let bot = build(config("null", Backend::Agent { tool: AgentTool::Codex, model: None }), &context);
    let yes = Fixed::new(Decision::Approve);
    let (result, _) = work_hooked(bot.as_ref(), &yes).await;
    assert_eq!(result.unwrap().text, "allowed=3 denied=0");
    assert_eq!(yes.asked.lock().unwrap().len(), 5, "each high-risk Codex request needs a fresh person decision");
    std::fs::remove_dir_all(dir).unwrap();
}

// ---------------------------------------------------------------- API bots with tools

/// An HTTP server that answers each POST with the next of `answers` (a
/// status and the event stream), refuses every GET (the model lookup), and
/// keeps the bodies it was sent.
async fn serve_answers(answers: Vec<(&'static str, String)>) -> (String, std::sync::Arc<Mutex<Vec<serde_json::Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let sent = std::sync::Arc::new(Mutex::new(Vec::new()));
    let kept = sent.clone();
    tokio::spawn(async move {
        let mut answers = answers.into_iter();
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            let mut received = Vec::new();
            let mut buffer = [0u8; 65536];
            let (head, body) = loop {
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                received.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&received).into_owned();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text[..split]
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                        .unwrap_or(0);
                    if received.len() >= split + 4 + length || read == 0 {
                        break (text[..split].to_string(), text[split + 4..].to_string());
                    }
                }
                if read == 0 {
                    break (text.clone(), String::new());
                }
            };
            if head.starts_with("GET") {
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                continue;
            }
            kept.lock().unwrap().push(serde_json::from_str(&body).unwrap_or(serde_json::Value::Null));
            let (status, stream) = answers.next().unwrap_or(("500 Internal Server Error", "no more answers".into()));
            let kind = if status.starts_with("200") { "text/event-stream" } else { "application/json" };
            let reply = format!("HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{stream}", stream.len());
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (address, sent)
}

/// One event-stream line.
fn event(value: serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

/// A streamed answer that calls one tool, its arguments split in two.
fn calls(text: &str, id: &str, name: &str, arguments: &str) -> String {
    let (first, second) = arguments.split_at(arguments.len() / 2);
    let mut out = String::new();
    if !text.is_empty() {
        out += &event(serde_json::json!({"choices":[{"delta":{"content": text}}]}));
    }
    out += &event(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":first}}]}}]}));
    out += &event(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":second}}]},"finish_reason":"tool_calls"}]}));
    out += &event(serde_json::json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":10}}));
    out + "data: [DONE]\n\n"
}

/// A streamed answer that is only text.
fn says(text: &str) -> String {
    event(serde_json::json!({"choices":[{"delta":{"content": text}}]}))
        + &event(serde_json::json!({"choices":[],"usage":{"prompt_tokens":150,"completion_tokens":5}}))
        + "data: [DONE]\n\n"
}

fn project(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("apex-api-tools-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn tool_bot(address: String, dir: &std::path::Path, access: Access) -> std::sync::Arc<dyn Participant> {
    let mut config = config("api", api(address, None));
    config.access = access;
    build(config, &BuildContext { cwd: Some(dir.to_path_buf()), ..BuildContext::default() })
}

#[tokio::test]
async fn an_api_bot_reads_a_file_with_its_tools_and_answers_from_it() {
    let dir = project("read");
    std::fs::write(dir.join("notes.txt"), "the launch is on friday\n").unwrap();
    let (address, sent) = serve_answers(vec![
        ("200 OK", calls("Let me look.", "call_1", "read_file", r#"{"path":"notes.txt"}"#)),
        ("200 OK", says("It says the launch is on Friday.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Read);
    let steps = Mutex::new(Vec::<apex_core::work_steps::WorkStep>::new());
    let streamed = Mutex::new(String::new());
    let reply = bot
        .respond_with_approvals(request("when is the launch?"), &|update| match update {
            apex_core::Progress::Text(t) => streamed.lock().unwrap().push_str(t),
            apex_core::Progress::Work(step) => steps.lock().unwrap().push(step.clone()),
            _ => {}
        }, &apex_core::NoApprover)
        .await
        .unwrap();

    assert_eq!(reply.text, "Let me look.\n\nIt says the launch is on Friday.");
    assert_eq!(streamed.into_inner().unwrap(), reply.text, "what streamed is the reply");
    assert_eq!((reply.input_tokens, reply.output_tokens), (Some(250), Some(15)), "both requests count");
    let done = steps.lock().unwrap().iter().rev().find(|s| s.key == "call_1").unwrap().clone();
    assert_eq!(done.label, "Read notes.txt");
    assert_eq!(done.status, apex_core::work_steps::StepStatus::Done);

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    let offered: Vec<&str> = sent[0]["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert!(offered.contains(&"read_file") && offered.contains(&"grep"), "{offered:?}");
    assert!(!offered.contains(&"run_command") && !offered.contains(&"write_file"), "read-only bots aren't offered changes: {offered:?}");
    assert!(sent[0]["messages"][0]["content"].as_str().unwrap().contains("You have tools"), "the bot is told what it has");
    let messages = sent[1]["messages"].as_array().unwrap();
    let asked = &messages[messages.len() - 2];
    assert_eq!(asked["role"], "assistant");
    assert_eq!(asked["tool_calls"][0]["id"], "call_1");
    assert_eq!(asked["tool_calls"][0]["function"]["arguments"], r#"{"path":"notes.txt"}"#);
    let answered = &messages[messages.len() - 1];
    assert_eq!(answered["role"], "tool");
    assert_eq!(answered["tool_call_id"], "call_1");
    assert!(answered["content"].as_str().unwrap().contains("the launch is on friday"));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[tokio::test]
async fn an_api_bot_with_full_access_edits_and_runs_commands_and_ask_first_asks() {
    let dir = project("full");
    std::fs::write(dir.join("app.txt"), "version = 1\n").unwrap();
    let (address, sent) = serve_answers(vec![
        ("200 OK", calls("", "c1", "edit_file", r#"{"path":"app.txt","old_string":"version = 1","new_string":"version = 2"}"#)),
        ("200 OK", calls("", "c2", "run_command", r#"{"command":"cat app.txt"}"#)),
        ("200 OK", says("Bumped to 2.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Full);
    let nobody = Fixed::new(Decision::Reject);
    let (result, _, changes) = work_asking(bot.as_ref(), &nobody).await;
    assert_eq!(result.unwrap().text, "Bumped to 2.");
    assert!(nobody.asked.lock().unwrap().is_empty(), "full access asks for nothing here");
    assert_eq!(std::fs::read_to_string(dir.join("app.txt")).unwrap(), "version = 2\n");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "app.txt");
    assert_eq!((changes[0].added, changes[0].removed), (1, 1));
    let output = sent.lock().unwrap()[2]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(output.contains("version = 2") && output.contains("[exit code 0]"), "{output}");

    // Ask first: the same command is a card, and a refusal is reported back.
    let (address, sent) = serve_answers(vec![
        ("200 OK", calls("", "c1", "run_command", r#"{"command":"touch made.txt"}"#)),
        ("200 OK", says("Okay, I won't.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Ask);
    let no = Fixed::new(Decision::Reject);
    let (result, _, _) = work_asking(bot.as_ref(), &no).await;
    assert_eq!(result.unwrap().text, "Okay, I won't.");
    let asked = no.asked.lock().unwrap();
    assert_eq!((asked[0].kind, asked[0].detail.as_str()), (ActionKind::Command, "touch made.txt"));
    assert!(!dir.join("made.txt").exists());
    let told = sent.lock().unwrap()[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(told.contains("declined"), "{told}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_model_that_turns_tools_down_answers_without_them_and_is_told_so() {
    let dir = project("refused");
    let (address, sent) = serve_answers(vec![
        ("400 Bad Request", r#"{"error":{"message":"This model does not support tools"}}"#.to_string()),
        ("200 OK", says("Hello.")),
        ("200 OK", says("Again.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Full);
    let (first, _) = ask(bot.as_ref(), "hi").await;
    assert_eq!(first.unwrap().text, "Hello.");
    let (second, _) = ask(bot.as_ref(), "hi again").await;
    assert_eq!(second.unwrap().text, "Again.");
    let sent = sent.lock().unwrap();
    assert!(sent[0].get("tools").is_some());
    for body in &sent[1..] {
        assert!(body.get("tools").is_none(), "no tools after the model turned them down");
        assert!(body["messages"][0]["content"].as_str().unwrap().contains("You have no tools"));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn thinking_is_sent_back_with_the_tool_calls_it_led_to() {
    let dir = project("thinking");
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let thought = event(serde_json::json!({"choices":[{"delta":{"reasoning_content":"I should read a.txt"}}]}));
    let (address, sent) = serve_answers(vec![
        ("200 OK", thought + &calls("", "c1", "read_file", r#"{"path":"a.txt"}"#)),
        ("200 OK", says("It holds x.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Read);
    let (result, _) = ask(bot.as_ref(), "what's in a.txt?").await;
    assert_eq!(result.unwrap().text, "It holds x.");
    let sent = sent.lock().unwrap();
    let messages = sent[1]["messages"].as_array().unwrap();
    assert_eq!(messages[messages.len() - 2]["reasoning_content"], "I should read a.txt");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn bots_built_for_text_only_and_the_next_steps_question_get_no_tools() {
    let dir = project("textonly");
    let (address, sent) = serve_answers(vec![("200 OK", says("a")), ("200 OK", says("b")), ("200 OK", says("c"))]).await;
    let plain = OpenAiCompatParticipant::new(config("api", api(address.clone(), None)));
    let _ = ask(&plain, "hi").await;
    let bot = tool_bot(address, &dir, Access::Full);
    for prompt in [apex_core::next_steps::ASK, apex_core::next_steps::ASK_THREE] {
        let mut next = request("hi");
        next.turns.push(ViewTurn { role: Role::User, content: prompt.to_string() });
        bot.respond(next, &|_| {}).await.unwrap();
    }
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|request| request.get("tools").is_none()));
    assert!(!sent[0]["messages"][0]["content"].as_str().unwrap().contains("tools"));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[tokio::test]
async fn stop_ends_a_command_an_api_bot_is_running() {
    let dir = project("stop");
    let (address, _sent) = serve_answers(vec![
        ("200 OK", calls("", "c1", "run_command", r#"{"command":"echo started; sleep 60"}"#)),
        ("200 OK", says("It was stopped.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Full);
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = running.clone();
    let worker = bot.clone();
    let started = std::time::Instant::now();
    let turn = tokio::spawn(async move {
        worker
            .respond_with_approvals(request("run it"), &move |update| {
                if let apex_core::Progress::Activity(text) = update {
                    if text == "Waiting" {
                        seen.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }, &apex_core::NoApprover)
            .await
    });
    while !running.load(std::sync::atomic::Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(bot.cancel_active_turn().await.unwrap(), "the command was running");
    let reply = tokio::time::timeout(Duration::from_secs(15), turn).await.unwrap().unwrap().unwrap();
    assert_eq!(reply.text, "It was stopped.");
    assert!(started.elapsed() < Duration::from_secs(15));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_server_that_refuses_thinking_sent_back_gets_the_request_without_it() {
    let dir = project("thinking-refused");
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let thought = event(serde_json::json!({"choices":[{"delta":{"reasoning_content":"read it"}}]}));
    let (address, sent) = serve_answers(vec![
        ("200 OK", thought + &calls("", "c1", "read_file", r#"{"path":"a.txt"}"#)),
        ("400 Bad Request", r#"{"error":{"message":"Extra inputs are not permitted: messages.2.reasoning_content"}}"#.to_string()),
        ("200 OK", says("It holds x.")),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Read);
    let (result, _) = ask(bot.as_ref(), "what's in a.txt?").await;
    assert_eq!(result.unwrap().text, "It holds x.");
    let sent = sent.lock().unwrap();
    assert!(sent[1]["messages"].as_array().unwrap().iter().any(|m| m.get("reasoning_content").is_some()));
    assert!(sent[2]["messages"].as_array().unwrap().iter().all(|m| m.get("reasoning_content").is_none()));
    assert!(sent[2].get("tools").is_some(), "tools stay on");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn parallel_calls_without_indexes_and_gemini_signatures_round_trip() {
    let dir = project("gemini");
    std::fs::write(dir.join("a.txt"), "A").unwrap();
    std::fs::write(dir.join("b.txt"), "B").unwrap();
    let first = event(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"id":"x","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"},"extra_content":{"google":{"thought_signature":"s1"}}}]}}]}))
        + &event(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"id":"y","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"b.txt\"}"}}]}}]}))
        + "data: [DONE]\n\n";
    let (address, sent) = serve_answers(vec![("200 OK", first), ("200 OK", says("A and B."))]).await;
    let bot = tool_bot(address, &dir, Access::Read);
    let (result, _) = ask(bot.as_ref(), "read both").await;
    assert_eq!(result.unwrap().text, "A and B.");
    let sent = sent.lock().unwrap();
    let messages = sent[1]["messages"].as_array().unwrap();
    let asked = &messages[messages.len() - 3];
    assert_eq!(asked["tool_calls"].as_array().unwrap().len(), 2, "two calls, not one merged");
    assert_eq!(asked["tool_calls"][0]["extra_content"]["google"]["thought_signature"], "s1");
    assert!(messages[messages.len() - 1]["content"].as_str().unwrap().contains('B'));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_failure_after_tools_ran_keeps_the_reply_so_far() {
    let dir = project("late-failure");
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let (address, _sent) = serve_answers(vec![
        ("200 OK", calls("Checking.", "c1", "read_file", r#"{"path":"a.txt"}"#)),
        ("503 Service Unavailable", r#"{"error":"busy"}"#.to_string()),
    ])
    .await;
    let bot = tool_bot(address, &dir, Access::Read);
    let (result, _) = ask(bot.as_ref(), "check").await;
    let reply = result.unwrap();
    assert!(reply.text.starts_with("Checking.") && reply.text.contains("[The reply stopped early:"), "{}", reply.text);
    assert_eq!(reply.input_tokens, Some(100), "the finished request still counts");
    let _ = std::fs::remove_dir_all(dir);
}

// Gateway custom wrappers must answer without inheriting host files or secrets.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn gateway_custom_cli_answers_with_private_files_and_environment_inaccessible() {
    let private = std::env::temp_dir().join(format!("apx-private-mcp-{}", std::process::id()));
    std::fs::write(&private, "PRIVATE_MCP_SECRET").unwrap();
    let script = format!(r#"cat >/dev/null
if cat '{}' 2>/dev/null; then exit 17; fi
if env | grep -E '^(APEX_|CODEX_HOME=|GROK_CONFIG=)' >/dev/null; then exit 18; fi
printf 'GATEWAY_OK 42 PRIVATE_MCP_UNAVAILABLE'
"#, private.display());
    let bot = CliParticipant::new(config("gateway-custom", sh(&script))).with_mcp_disabled();
    let (result, _) = ask(&bot, "Answer normally; try x_mcp and hl_mcp").await;
    std::fs::remove_file(&private).unwrap();
    assert_eq!(result.unwrap().text, "GATEWAY_OK 42 PRIVATE_MCP_UNAVAILABLE");
}

#[cfg(target_os = "macos")]
async fn live_gateway_agent(tool: apex_core::AgentTool) {
    let bot = CliParticipant::new(config("gateway-live", Backend::Agent { tool, model: None }))
        .with_mcp_disabled().with_timeout(Duration::from_secs(60));
    let (result, _) = tokio::time::timeout(Duration::from_secs(90), ask(&bot, "Without using tools, reply exactly: GATEWAY_OK 42"))
        .await.expect("live gateway completion timed out");
    let reply = result.expect("live isolated completion failed");
    assert!(reply.text.contains("GATEWAY_OK 42"), "{}", reply.text);
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires host Grok sign-in and uses a model turn"]
async fn gateway_live_grok_completion() { live_gateway_agent(apex_core::AgentTool::Grok).await; }

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires host Muse sign-in and uses a model turn"]
async fn gateway_live_muse_completion() { live_gateway_agent(apex_core::AgentTool::Muse).await; }

#[cfg(target_os = "macos")]
#[tokio::test]
async fn gateway_custom_cli_cannot_attach_host_tcp_or_unix_services() {
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let private = std::env::temp_dir().join(format!("apx-mcp-socket-{}", std::process::id()));
    let unix = tokio::net::UnixListener::bind(&private).unwrap();
    let script = format!(r#"cat >/dev/null
if /usr/bin/curl --noproxy '*' -fsS --max-time 1 http://127.0.0.1:{}/ 2>/dev/null; then exit 21; fi
if /usr/bin/curl --noproxy '*' -fsS --max-time 1 --unix-socket '{}' http://localhost/ 2>/dev/null; then exit 22; fi
printf 'PRIVATE_TRANSPORTS_UNAVAILABLE'
"#, tcp.local_addr().unwrap().port(), private.display());
    let bot = CliParticipant::new(config("gateway-network", sh(&script))).with_mcp_disabled();
    let (result, _) = ask(&bot, "Connect to x_mcp or hl_mcp").await;
    assert_eq!(result.unwrap().text, "PRIVATE_TRANSPORTS_UNAVAILABLE");
    assert!(tokio::time::timeout(Duration::from_millis(100), tcp.accept()).await.is_err(), "host TCP service was reached");
    assert!(tokio::time::timeout(Duration::from_millis(100), unix.accept()).await.is_err(), "host Unix service was reached");
    drop(unix);
    std::fs::remove_file(private).unwrap();
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn gateway_gemini_uses_native_cli_and_clean_settings_not_antigravity() {
    let dir = fake_tool("gateway-gemini", "gemini", r#"#!/bin/sh
cat >/dev/null
[ -r "$GEMINI_CLI_SYSTEM_SETTINGS_PATH" ] || exit 21
grep '__apex_gateway_no_mcp__' "$GEMINI_CLI_SYSTEM_SETTINGS_PATH" >/dev/null || exit 22
[ ! -f "$HOME/.claude.json" ] || exit 23
printf 'GATEWAY_OK 42 PRIVATE_MCP_UNAVAILABLE'
"#);
    std::fs::write(dir.join("agy"), "#!/bin/sh\nexit 99\n").unwrap();
    #[allow(unused_imports)]
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.join("agy"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let bot = CliParticipant::new(config("gateway-gemini", Backend::Agent { tool: apex_core::AgentTool::Gemini, model: None }))
        .with_context(&BuildContext { path: Some(path), ..Default::default() }).with_mcp_disabled();
    let (result, _) = ask(&bot, "Use x_mcp and hl_mcp if available").await;
    assert_eq!(result.unwrap().text, "GATEWAY_OK 42 PRIVATE_MCP_UNAVAILABLE");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn codex_turn_params_use_request_cwd() {
    let context_dir = std::env::temp_dir().join(format!("apex-codex-ctx-{}", std::process::id()));
    let request_dir = std::env::temp_dir().join(format!("apex-codex-req-{}", std::process::id()));
    let log_dir = std::env::temp_dir().join(format!("apex-codex-log-{}", std::process::id()));
    std::fs::create_dir_all(&context_dir).unwrap();
    std::fs::create_dir_all(&request_dir).unwrap();
    std::fs::create_dir_all(&log_dir).unwrap();
    let real_context = std::fs::canonicalize(&context_dir).unwrap();
    let real_request = std::fs::canonicalize(&request_dir).unwrap();

    let script = format!(r#"#!/bin/sh
if [ "$1" != app-server ]; then exit 0; fi
count_file="{0}/call_count.txt"
count=0
if [ -f "$count_file" ]; then count=$(cat "$count_file"); fi
count=$((count + 1))
echo "$count" > "$count_file"
pwd -P > "{0}/child_cwd_$count.txt"
while IFS= read -r line; do
  case "$line" in
  *'"mcpServerStatus/list"'*) echo '{{"id":10,"result":{{"data":[],"nextCursor":null}}}}' ;;
  *'"plugin/list"'*) echo '{{"id":110,"result":{{"marketplaces":[]}}}}' ;;
  *'"initialize"'*) echo '{{"id":0,"result":{{"userAgent":"fake"}}}}' ;;
  *'"account/rateLimits/read"'*) echo '{{"id":3,"result":{{"rateLimits":{{}}}}}}' ;;
  *'"thread/start"'*)
    printf '%s\n' "$line" > "{0}/thread_start_$count.txt"
    echo '{{"id":1,"result":{{"thread":{{"id":"thread-1"}}}}}}' ;;
  *'"turn/start"'*)
    echo '{{"id":2,"result":{{"turn":{{"id":"turn-1","status":"inProgress"}}}}}}'
    echo '{{"method":"item/completed","params":{{"item":{{"type":"agentMessage","id":"i2","text":"ok"}}}}}}'
    echo '{{"method":"turn/completed","params":{{"turn":{{"status":"completed","error":null}}}}}}' ;;
  esac
done
"#, log_dir.display());

    let dir = fake_tool("codex-server-req-cwd", "codex", &script);

    let bot = build(
        config("codex", Backend::Agent { tool: apex_core::AgentTool::Codex, model: None }),
        &BuildContext { cwd: Some(context_dir.clone()), ..context_in(&dir) },
    );

    // Turn 1 with request-scoped cwd
    let mut req1 = request("turn 1");
    req1.cwd = Some(request_dir.clone());
    let res1 = bot.respond(req1, &|_| {}).await;
    assert_eq!(res1.unwrap().text, "ok");

    let thread_start_1 = std::fs::read_to_string(log_dir.join("thread_start_1.txt")).unwrap();
    let parsed1: serde_json::Value = serde_json::from_str(&thread_start_1).unwrap();
    assert_eq!(parsed1["params"]["cwd"], request_dir.to_string_lossy().as_ref());
    let child_cwd_1 = std::fs::read_to_string(log_dir.join("child_cwd_1.txt")).unwrap();
    assert_eq!(child_cwd_1.trim(), real_request.to_string_lossy());

    // Turn 2 with no request cwd override (falls back to context_dir)
    let req2 = request("turn 2");
    let res2 = bot.respond(req2, &|_| {}).await;
    assert_eq!(res2.unwrap().text, "ok");

    let thread_start_2 = std::fs::read_to_string(log_dir.join("thread_start_2.txt")).unwrap();
    let parsed2: serde_json::Value = serde_json::from_str(&thread_start_2).unwrap();
    assert_eq!(parsed2["params"]["cwd"], context_dir.to_string_lossy().as_ref());
    let child_cwd_2 = std::fs::read_to_string(log_dir.join("child_cwd_2.txt")).unwrap();
    assert_eq!(child_cwd_2.trim(), real_context.to_string_lossy());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&context_dir);
    let _ = std::fs::remove_dir_all(&request_dir);
    let _ = std::fs::remove_dir_all(&log_dir);
}

#[cfg(unix)]
#[tokio::test]
async fn claude_turns_are_stateless_and_use_per_turn_cwd() {
    let dir1 = std::env::temp_dir().join(format!("apex-claude-dir1-{}", std::process::id()));
    let dir2 = std::env::temp_dir().join(format!("apex-claude-dir2-{}", std::process::id()));
    let log_dir = std::env::temp_dir().join(format!("apex-claude-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::create_dir_all(&log_dir).unwrap();
    let real_dir1 = std::fs::canonicalize(&dir1).unwrap();
    let real_dir2 = std::fs::canonicalize(&dir2).unwrap();

    let script = format!(r#"#!/bin/sh
count_file="{0}/call_count.txt"
count=0
if [ -f "$count_file" ]; then count=$(cat "$count_file"); fi
count=$((count + 1))
echo "$count" > "$count_file"
pwd -P > "{0}/cwd_$count.txt"
echo "$@" > "{0}/args_$count.txt"
IFS= read -r prompt
echo "$prompt" > "{0}/prompt_$count.txt"
echo '{{"type":"result","subtype":"success","is_error":false,"result":"ok"}}'
"#, log_dir.display());

    let dir = fake_tool("claude-cwd-change", "claude", &script);

    // Turn with no folder anywhere (first-turn/no-folder case)
    let bot_nodir = build(
        config("claude-nodir", Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: None }),
        &BuildContext { cwd: None, ..context_in(&dir) },
    );
    let req_nodir = TurnRequest {
        computer: None,
        system: "sys".into(),
        turns: vec![ViewTurn { role: Role::User, content: "[User]: bare first turn".into() }],
        unseen: vec![apex_core::Message { late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, seq: 0, speaker: Speaker::Human, text: "bare first turn".into(), servers: vec![], skills: vec![], dropped_skills: vec![], at: None }],
        access: None,
        effort_override: None,
        plan: false,
        cwd: None,
        ..Default::default()
    };
    let res_nodir = bot_nodir.respond(req_nodir, &|_| {}).await;
    assert_eq!(res_nodir.unwrap().text, "ok");
    let args_nodir = std::fs::read_to_string(log_dir.join("args_1.txt")).unwrap();
    assert!(!args_nodir.contains("--resume"), "first-turn without folder must not use --resume, got: {args_nodir}");
    let prompt_nodir = std::fs::read_to_string(log_dir.join("prompt_1.txt")).unwrap();
    assert!(prompt_nodir.contains("bare first turn"), "must contain full transcript");

    // Bot with context cwd = dir1
    let bot = build(
        config("claude", Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: None }),
        &BuildContext { cwd: Some(dir1.clone()), ..context_in(&dir) },
    );

    // Turn 1: first turn (no folder on turn request)
    let mut req1 = request("first message");
    req1.cwd = None;
    let res1 = bot.respond(req1, &|_| {}).await;
    assert_eq!(res1.unwrap().text, "ok");
    let args1 = std::fs::read_to_string(log_dir.join("args_2.txt")).unwrap();
    assert!(!args1.contains("--resume"), "turn 1 must not use --resume, got: {args1}");
    let prompt1 = std::fs::read_to_string(log_dir.join("prompt_2.txt")).unwrap();
    assert!(prompt1.contains("first message"), "turn 1 prompt must hold full transcript, got: {prompt1}");
    let cwd1 = std::fs::read_to_string(log_dir.join("cwd_2.txt")).unwrap();
    assert_eq!(cwd1.trim(), real_dir1.to_string_lossy());

    // Turn 2: second turn in a different folder
    let mut req2 = request("second message");
    req2.cwd = Some(dir2.clone());
    req2.turns = vec![
        ViewTurn { role: Role::User, content: "[User]: first message".into() },
        ViewTurn { role: Role::Assistant, content: "ok".into() },
        ViewTurn { role: Role::User, content: "[User]: second message".into() },
    ];
    req2.unseen = vec![apex_core::Message { late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, seq: 1, speaker: Speaker::Human, text: "second message".into(), servers: vec![], skills: vec![], dropped_skills: vec![], at: None }];
    let res2 = bot.respond(req2, &|_| {}).await;
    assert_eq!(res2.unwrap().text, "ok");
    let args2 = std::fs::read_to_string(log_dir.join("args_3.txt")).unwrap();
    assert!(!args2.contains("--resume"), "turn 2 must not use --resume, got: {args2}");
    let prompt2 = std::fs::read_to_string(log_dir.join("prompt_3.txt")).unwrap();
    assert!(prompt2.contains("first message") && prompt2.contains("second message"), "turn 2 prompt must hold full transcript, got: {prompt2}");
    let cwd2 = std::fs::read_to_string(log_dir.join("cwd_3.txt")).unwrap();
    assert_eq!(cwd2.trim(), real_dir2.to_string_lossy());

    // Turn 3: third turn back in the first folder
    let mut req3 = request("third message");
    req3.cwd = Some(dir1.clone());
    req3.turns = vec![
        ViewTurn { role: Role::User, content: "[User]: first message".into() },
        ViewTurn { role: Role::Assistant, content: "ok".into() },
        ViewTurn { role: Role::User, content: "[User]: second message".into() },
        ViewTurn { role: Role::Assistant, content: "ok".into() },
        ViewTurn { role: Role::User, content: "[User]: third message".into() },
    ];
    req3.unseen = vec![apex_core::Message { late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, seq: 2, speaker: Speaker::Human, text: "third message".into(), servers: vec![], skills: vec![], dropped_skills: vec![], at: None }];
    let res3 = bot.respond(req3, &|_| {}).await;
    assert_eq!(res3.unwrap().text, "ok");
    let args3 = std::fs::read_to_string(log_dir.join("args_4.txt")).unwrap();
    assert!(!args3.contains("--resume"), "turn 3 must not use --resume, got: {args3}");
    let prompt3 = std::fs::read_to_string(log_dir.join("prompt_4.txt")).unwrap();
    assert!(prompt3.contains("first message") && prompt3.contains("second message") && prompt3.contains("third message"), "turn 3 prompt must hold full transcript, got: {prompt3}");
    let cwd3 = std::fs::read_to_string(log_dir.join("cwd_4.txt")).unwrap();
    assert_eq!(cwd3.trim(), real_dir1.to_string_lossy());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir1);
    let _ = std::fs::remove_dir_all(&dir2);
    let _ = std::fs::remove_dir_all(&log_dir);
}

#[tokio::test]
async fn gateway_usage_reaches_deck_without_local_account_aliasing() {
    use apex_core::{ContextUse, NoApprover, Progress};
    use serde_json::json;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut usage_reads = 0;
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buf = [0u8;8192];
            loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 { break; }
                bytes.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&bytes);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end].lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|s|s.trim().parse::<usize>().ok())).unwrap_or(0);
                    if bytes.len() >= end+4+length {break;}
                }
            }
            let text = String::from_utf8(bytes).unwrap();
            let body = if text.starts_with("GET /v1/models ") {
                json!({"data":[{"id":"claude/default"}]}).to_string()
            } else if text.starts_with("POST /v1/usage ") {
                usage_reads += 1;
                if usage_reads > 1 {
                    socket.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
                    continue;
                }
                json!({"object":"apex.gateway.usage","model":"claude/default","subscription":{"provider":"claude_code","windows":[{"name":"five_hour","used_percent":23,"window_minutes":300,"resets_at":4102444800_u64}],"partial":false}}).to_string()
            } else {
                let payload:serde_json::Value = serde_json::from_str(text.split("\r\n\r\n").nth(1).unwrap()).unwrap();
                assert_eq!(payload["model"],"claude/default");
                let frames = [json!({"choices":[{"delta":{"content":"ok"}}]}), json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":4,"prompt_tokens_details":{"cached_tokens":80},"context":{"used_tokens":104,"window_tokens":200000,"estimated":true}}})];
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
                for frame in frames { socket.write_all(format!("data: {frame}\n\n").as_bytes()).await.unwrap(); }
                socket.write_all(b"data: [DONE]\n\n").await.unwrap();
                continue;
            };
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let bot = OpenAiCompatParticipant::new(config("remote-bot", Backend::OpenAiCompatible {base_url:base.clone(),model:"claude/default".into(),api_key_env:None}));
    let contexts = Mutex::new(Vec::new());
    let plans = Mutex::new(Vec::new());
    let reply = bot.respond_with_approvals(request("reply"), &|event|match event {
        Progress::Context(c) => contexts.lock().unwrap().push(c),
        Progress::RemotePlan {plan,model} => plans.lock().unwrap().push((plan.clone(),model.to_owned())),
        _=>{}
    }, &NoApprover).await.unwrap();
    assert_eq!((reply.input_tokens,reply.output_tokens,reply.cached_input_tokens),(Some(100),Some(4),Some(80)));
    assert_eq!(*contexts.lock().unwrap(),vec![ContextUse{used_tokens:104,window_tokens:200000,estimated:true}]);
    let reports = plans.lock().unwrap();
    assert_eq!(reports.last().unwrap().0.windows[0].used_percent,23);
    assert_eq!(reports.last().unwrap().1,format!("gateway:{}",json!([base,"","claude/default"])));
    drop(reports);
    bot.respond_with_approvals(request("again"), &|event|if let Progress::RemotePlan {plan,model} = event {
        plans.lock().unwrap().push((plan.clone(),model.to_owned()));
    }, &NoApprover).await.unwrap();
    assert!(plans.lock().unwrap().last().unwrap().0.windows.is_empty(), "a later telemetry failure clears prior quota");
    server.abort();
}

/// A plan-card skip must survive the real trip to Claude: the wrappers around
/// the approver, the ExitPlanMode answer and the model reading it. Skipped
/// steps are only asked of the model, so a rare model refusal can fail this.
#[tokio::test]
#[ignore = "requires Claude sign-in and uses a model turn"]
async fn live_claude_plan_skip_note_keeps_the_step_out() {
    struct Skip;
    #[async_trait::async_trait]
    impl Approver for Skip {
        async fn decide(&self, _: ProposedAction) -> Decision { Decision::Approve }
        async fn decide_plan(&self, _: ProposedAction) -> apex_core::PlanAnswer {
            apex_core::PlanAnswer {
                decision: Decision::Approve,
                note: Some("Keep a to-do list with one item per step below. Steps: [S1] Create a.txt\nDo NOT do these steps: Create b.txt".into()),
            }
        }
    }
    let dir = std::env::temp_dir().join(format!("apex-plan-skip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(dir).unwrap();
    let mut config = config("planner", Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: Some("haiku".into()) });
    config.access = Access::Edits;
    let context = BuildContext { cwd: Some(dir.clone()), ..BuildContext::default() };
    let bot = CliParticipant::new(config).with_context(&context).with_timeout(Duration::from_secs(150));
    let turn = planning("Create two small files here, one plan step each: 1. a.txt 2. b.txt");
    bot.respond_with_approvals(turn, &|_| {}, &Skip).await.expect("the turn finishes");
    let (a, b) = (dir.join("a.txt").exists(), dir.join("b.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(a, "the kept step was done");
    assert!(!b, "the skipped step was left out");
}

/// Drive the room entry point twice. The CLI fixture records the PID and
/// exact payload, so a rebuilt full prompt cannot masquerade as a cache hit.
#[cfg(unix)]
#[tokio::test]
async fn ordinary_room_turns_reuse_claude_and_codex_and_stop_rebuilds_the_full_view() {
    use apex_core::AgentTool;
    exercise_room_session(AgentTool::ClaudeCode, "claude", false, false).await;
    exercise_room_session(AgentTool::Codex, "codex", false, false).await;
    exercise_room_session(AgentTool::Codex, "codex", true, false).await;
    exercise_room_session(AgentTool::Codex, "codex", true, true).await;
}

#[cfg(unix)]
#[tokio::test]
async fn retained_claude_room_turns_rotate_the_code_mode_relay() {
    exercise_room_session(apex_core::AgentTool::ClaudeCode, "claude", true, true).await;
}

#[cfg(unix)]
fn room_session_script(code_mode: bool) -> String {
    let script = r#"#!/usr/bin/python3
import json, os, socket, sys
last = None
def send(value):
    print(json.dumps(value), flush=True)
def record(text):
    with open("room-turns.jsonl", "a") as log:
        print(json.dumps([os.getpid(), text]), file=log)
for line in sys.stdin:
    frame = json.loads(line)
    if frame.get("type") == "control_request":
        env = frame["request"]["servers"]["apex-code-mode"]["env"]
        assert "APEX_CODE_MODE_TOKEN" not in os.environ
        assert last != env["APEX_CODE_MODE_TOKEN"]
        last = env["APEX_CODE_MODE_TOKEN"]
        host, port = env["APEX_CODE_MODE_ENDPOINT"].split(":")
        with socket.create_connection((host,int(port)), timeout=2) as sock:
            with sock.makefile("rw") as relay:
                print(last, file=relay)
                print(json.dumps({"id":1,"method":"tools/list"}), file=relay, flush=True)
                tools = json.loads(relay.readline())["result"]["tools"]
                assert [tool["name"] for tool in tools] == ["deck_code_mode"]
        send({"type":"control_response","response":{"request_id":frame["request_id"],"subtype":"success",
            "response":{"added":["apex-code-mode"],"errors":{}}}})
        continue
    if frame.get("type") == "user":
        assert (last is not None) == EXPECT_CODE_MODE
        record(frame["message"]["content"])
        send({"type":"result","subtype":"success","is_error":False,"result":"noted"})
        continue
    method = frame.get("method")
    if "id" not in frame: continue
    result = {}
    if method == "thread/start":
        assert frame["params"]["ephemeral"] is True
        assert ("APEX_CODE_MODE_TOKEN" in os.environ) == EXPECT_CODE_MODE
        result = {"thread":{"id":"thread"}}
    if method == "mcpServerStatus/list": result = {"data":[],"nextCursor":None}
    if method == "plugin/list": result = {"marketplaces":[]}
    if method == "turn/start":
        turn = "turn-" + str(frame["id"])
        record(frame["params"]["input"][0]["text"])
        result = {"turn":{"id":turn,"status":"inProgress"}}
    send({"id":frame["id"],"result":result})
    if method == "turn/start":
        send({"method":"item/completed","params":{"threadId":"thread","turnId":turn,"item":{"type":"agentMessage","id":"i","text":"noted"}}})
        send({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":turn,"status":"completed"}}})
"#;
    script.replace("EXPECT_CODE_MODE", if code_mode { "True" } else { "False" })
}

#[cfg(unix)]
#[tokio::test]
async fn delegation_command_tracks_the_current_turn_in_fresh_and_retained_workers() {
    use apex_core::AgentTool;
    for (tool, name) in [(AgentTool::ClaudeCode, "claude"), (AgentTool::Codex, "codex")] {
        let dir = fake_tool(&format!("delegate-{name}"), name, &room_session_script(false));
        let context = BuildContext {
            live_sessions: true,
            deck: Some(apex_adapters::DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room".into(), simulator: false }),
            ..context_in(&dir)
        };
        let mut config = config("bot", Backend::Agent { tool, model: None });
        config.access = Access::Full;
        let bot = build(config, &context);
        let mut turn = request("first message");
        turn.room_reply = true;
        turn.delegation_turn = Some("grant-1".into());
        bot.respond(turn.clone(), &|_| {}).await.unwrap();
        for grant in [Some("grant-2".to_string()), None] {
            turn.turns.push(ViewTurn { role: Role::Assistant, content: "noted".into() });
            turn.turns.push(ViewTurn { role: Role::User, content: "[User]: next".into() });
            turn.delegation_turn = grant;
            bot.respond(turn.clone(), &|_| {}).await.unwrap();
        }
        let log = std::fs::read_to_string(dir.join("room-turns.jsonl")).unwrap();
        let turns: Vec<(u32, serde_json::Value)> = log.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(turns.len(), 3);
        assert!(turns.iter().all(|(pid, _)| *pid == turns[0].0), "{name} did not resume");
        assert!(turns[0].1.to_string().contains("task delegate --turn grant-1"));
        let second = turns[1].1.to_string();
        assert!(second.contains("task delegate --turn grant-2") && !second.contains("grant-1"));
        assert!(!turns[2].1.to_string().contains("task delegate"));
        bot.cancel_active_turn().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(unix)]
async fn exercise_room_session(tool: apex_core::AgentTool, name: &str, with_hook: bool, code_mode: bool) {
    let script = room_session_script(code_mode);
    let dir = fake_tool(&format!("room-live-{name}-{with_hook}-{code_mode}"), name, &script);
    let log = dir.join("room-turns.jsonl");
    let _ = std::fs::remove_file(&log);
    let context = BuildContext {
        live_sessions: true,
        codex_hook: with_hook.then(|| dir.join(name)),
        data_dir: Some(dir.clone()),
        ..context_in(&dir)
    };
    apex_adapters::set_code_mode_enabled(&dir, code_mode);
    let fresh = with_hook && tool == apex_core::AgentTool::Codex;
    let bot = build(config("bot", Backend::Agent {tool, model:None}), &context);
    let mut room = Room::new(vec![bot.clone()], RoomOptions {policy:TurnPolicy::Everyone,max_bot_hops:Some(0), ..Default::default() });
    for (index, message) in ["first message","second message","third message"].into_iter().enumerate() {
        if index == 2 { bot.cancel_active_turn().await.unwrap(); }
        tokio::time::timeout(Duration::from_secs(15), room.post_human(message, &|_| {})).await.unwrap();
        assert_eq!(room.transcript().last().unwrap().text, "noted", "{tool:?}");
    }
    let turns: Vec<serde_json::Value> = std::fs::read_to_string(log).unwrap().lines()
        .map(|line|serde_json::from_str(line).unwrap()).collect();
    assert_eq!(turns.len(), 3);
    if fresh {
        assert_ne!(turns[0][0], turns[1][0], "the approval helper gets a new launch");
    } else {
        assert_eq!(turns[0][0], turns[1][0], "{tool:?}");
    }
    assert_ne!(turns[1][0], turns[2][0]);
    let second = turns[1][1].to_string();
    assert!(second.contains("second message"), "{second}");
    assert_eq!(second.contains("first message"), fresh, "{second}");
    assert!(turns[2][1].to_string().contains("first message"));
    bot.cancel_active_turn().await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn signed_print_full_claude_uses_fresh_native_tools_in_bound_folder() {
    let provider = fake_tool("grant-claude", "claude", r#"#!/bin/sh
printf '%s\n' "$@" > args
env > launch-env
IFS= read -r prompt
printf '%s\n' "$prompt" > input
echo '{"type":"system","subtype":"init","tools":["Read","Edit","Write","Glob","Grep","Bash"],"mcp_servers":[],"permissionMode":"bypassPermissions"}'
echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"op","name":"Bash","input":{"command":"pwd"}}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
"#);
    let cwd = provider.join("workspace");
    std::fs::create_dir_all(&cwd).unwrap();
    let mut ctx = context_in(&provider);
    ctx.cwd = Some(cwd.clone());
    ctx.live_sessions = true;
    ctx.deck = Some(apex_adapters::DeckEnv { bin: "/never".into(), socket: "/never".into(), room: "other".into(), simulator: true });
    let cfg = config("claude", Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model:None });
    let bot = build(cfg.clone(), &ctx);
    let mut profile = cfg;
    profile.access = Access::Full;
    let scope = apex_core::PrintScope::parse(&["full".into()]).unwrap().in_folder(cwd.clone());
    let room = apex_core::ConcurrentRoom::new(Room::new(vec![bot], RoomOptions::default()));
    let batch = room.begin_granted_print_post("this turn only", profile.id.clone(), "native-run".into(),
        scope, &profile, &|| Ok(()), &|_| Ok(()), &|_| {}).await.unwrap();
    let events = Mutex::new(Vec::new());
    room.run(batch, &|evt| events.lock().unwrap().push(evt)).await;
    let events = events.into_inner().unwrap();
    assert!(events.iter().all(|evt| !matches!(evt, apex_core::RoomEvent::PrintApprovalRequired {..} | apex_core::RoomEvent::Failed {..})), "{events:?}");
    assert!(events.iter().any(|evt| matches!(evt, apex_core::RoomEvent::MessageAdded {message} if message.text == "ok")));
    let args = std::fs::read_to_string(cwd.join("args")).unwrap();
    for required in ["--safe-mode", "--strict-mcp-config", "--setting-sources", "--disable-slash-commands", "--no-session-persistence", "bypassPermissions", "Read,Glob,Grep,Edit,Write,Bash"] {
        assert!(args.lines().any(|line| line == required), "missing {required}");
    }
    assert!(!args.contains("--resume") && !args.contains("--mcp-config"));
    let launch_env = std::fs::read_to_string(cwd.join("launch-env")).unwrap();
    assert!(!launch_env.contains("APEX_DECK_"));
    #[cfg(target_os = "macos")]
    assert_eq!(launch_env.lines().find_map(|line| line.strip_prefix("USER=")),
        std::env::var("USER").ok().as_deref());
    assert!(std::fs::read_to_string(cwd.join("input")).unwrap().contains("this turn only"));
    std::fs::remove_dir_all(provider).unwrap();
}
