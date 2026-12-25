use std::path::PathBuf;
use std::time::Duration;

use apex_cli::args::{self, Launch, OutputFormat, PrintArgs};
use apex_cli::print_mode::{
    assemble_prompt, classify_failure_exit, run_with_env, EventWriter, EXIT_AUTH, EXIT_OK,
    EXIT_TIMEOUT, EXIT_TURN_FAILED, EXIT_USAGE,
};
use apex_core::work_steps::{StepKind, StepStatus, WorkStep};
use apex_host::print_mode::PrintTurnStarted;
use serde_json::{json, Value};

#[test]
fn parses_print_mode_flags_and_rejects_invalid_combinations() {
    let data = std::env::temp_dir().join("apex-cli-print-args");
    let data_str = data.to_string_lossy().into_owned();

    let launch = args::parse(
        [
            "-p",
            "Summarise changes",
            "--agent",
            "claude",
            "--folder",
            "/tmp",
            "--timeout",
            "5m",
            "--output-format",
            "stream-json",
            "--data-dir",
            &data_str,
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();

    let Launch::Print(p) = launch else {
        panic!("expected Launch::Print");
    };
    assert_eq!(p.prompt.as_deref(), Some("Summarise changes"));
    assert_eq!(p.agent.as_deref(), Some("claude"));
    assert_eq!(p.folder, Some(PathBuf::from("/tmp")));
    assert_eq!(p.thread, None);
    assert_eq!(p.timeout, Duration::from_secs(300));
    assert_eq!(p.output_format, OutputFormat::StreamJson);

    // Piped-stdin form with no prompt argument after -p
    let launch = args::parse(
        ["--print", "--agent", "codex", "--data-dir", &data_str]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    let Launch::Print(p) = launch else {
        panic!("expected Launch::Print");
    };
    assert_eq!(p.prompt, None);
    assert_eq!(p.agent.as_deref(), Some("codex"));
    assert_eq!(p.output_format, OutputFormat::Text);

    // --folder and --thread are mutually exclusive
    let err = args::parse(
        [
            "-p",
            "hi",
            "--folder",
            "/tmp",
            "--thread",
            "t1",
            "--data-dir",
            &data_str,
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--folder") && err.contains("--thread"));

    // Print-only flags require -p
    let err = args::parse(
        ["--output-format", "json", "--data-dir", &data_str]
            .into_iter()
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("-p"));
}

#[test]
fn assembles_prompt_with_piped_stdin_and_rejects_empty() {
    assert_eq!(
        assemble_prompt(Some("Review this"), Some("diff --git a/x b/x")).unwrap(),
        "diff --git a/x b/x\n\nReview this"
    );
    assert_eq!(
        assemble_prompt(None, Some("only stdin")).unwrap(),
        "only stdin"
    );
    assert_eq!(
        assemble_prompt(Some("only arg"), None).unwrap(),
        "only arg"
    );
    assert!(assemble_prompt(None, None).is_err());
    assert!(assemble_prompt(Some("   "), Some("\n\t")).is_err());
}

#[test]
fn edit_summary_without_one_known_file_omits_path() {
    for title in ["Edit files", "Edit 2 files"] {
        let mut out = Vec::new();
        let mut writer = EventWriter::new(&mut out, OutputFormat::StreamJson, "run".into());
        writer.approval_required("thread", &apex_core::ProposedAction {
            kind: apex_core::ActionKind::Edit, title: title.into(), detail: "diff".into(),
            expires_at: None, risky: false,
            every_time: false,
        });
        let event: Value = serde_json::from_slice(&out).unwrap();
        assert!(event.get("path").is_none());
        assert_eq!(event["reason"], title);
    }
}

#[test]
fn event_writer_formats_text_json_and_stream_json() {
    let started = PrintTurnStarted {
        run_id: "run-1".into(),
        thread: "print-abc".into(),
        folder: "/tmp/repo".into(),
        agent: "claude".into(),
        agent_name: "Claude".into(),
        access: "read".into(),
        grant: None,
    };
    let step = WorkStep {
        key: "s1".into(),
        parent: None,
        kind: StepKind::Read,
        label: "Read Cargo.toml".into(),
        folder: None,
        detail: "Cargo.toml".into(),
        output: None,
        status: StepStatus::Done,
        exit_code: None,
        duration_ms: Some(12),
        output_cut: false,
    };

    // text
    let mut text_buf = Vec::new();
    let mut w = EventWriter::new(&mut text_buf, OutputFormat::Text, "run-1".into());
    w.emit_run_started(&started);
    w.emit_step(&step);
    w.emit_message("Hello world");
    w.finish(EXIT_OK, "completed");
    assert_eq!(String::from_utf8(text_buf).unwrap(), "Hello world\n");

    // json
    let mut json_buf = Vec::new();
    let mut w = EventWriter::new(&mut json_buf, OutputFormat::Json, "run-1".into());
    w.emit_run_started(&started);
    w.emit_step(&step);
    w.emit_message("Hello JSON");
    w.record_usage(Some(10), Some(5), None, None, false);
    w.finish(EXIT_OK, "completed");
    let obj: Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(obj["v"], 1);
    assert_eq!(obj["type"], "run_finished");
    assert_eq!(obj["exit"], 0);
    assert_eq!(obj["text"], "Hello JSON");
    assert_eq!(obj["approval"], Value::Null);
    assert_eq!(obj["usage"]["inputTokens"], 10);

    // stream-json
    let mut stream_buf = Vec::new();
    let mut w = EventWriter::new(&mut stream_buf, OutputFormat::StreamJson, "run-1".into());
    w.emit_run_started(&started);
    w.emit_step(&step);
    w.emit_message("Hello stream");
    w.finish(EXIT_OK, "completed");
    let lines: Vec<Value> = String::from_utf8(stream_buf)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["type"], "run_started");
    assert_eq!(lines[0]["seq"], 0);
    assert_eq!(lines[0]["access"], "read");
    assert_eq!(lines[1]["type"], "step");
    assert_eq!(lines[1]["seq"], 1);
    assert_eq!(lines[1]["path"], "Cargo.toml");
    assert_eq!(lines[2]["type"], "message");
    assert_eq!(lines[2]["seq"], 2);
    assert_eq!(lines[2]["text"], "Hello stream");
    assert_eq!(lines[3]["type"], "run_finished");
    assert_eq!(lines[3]["seq"], 3);
    assert_eq!(lines[3]["exit"], 0);
}

#[test]
fn classifies_auth_and_quota_failures_as_exit_4() {
    assert_eq!(classify_failure_exit("Provider not signed in"), EXIT_AUTH);
    assert_eq!(classify_failure_exit("insufficient_quota"), EXIT_AUTH);
    assert_eq!(classify_failure_exit("unexpected EOF"), EXIT_TURN_FAILED);
}

#[tokio::test]
async fn empty_input_emits_run_finished_in_json_and_stream_json() {
    let data = std::env::temp_dir().join("apex-cli-empty-input");
    for (format, stdin) in [
        (OutputFormat::Json, None),
        (OutputFormat::Json, Some("   \n\t".to_string())),
        (OutputFormat::StreamJson, None),
        (OutputFormat::StreamJson, Some("   ".to_string())),
    ] {
        let args = PrintArgs {
            data: data.clone(),
            connect_deck: true,
            prompt: None,
            agent: None,
            folder: Some(std::env::temp_dir()),
            thread: None,
            grant: None,
            allow: vec![],
            timeout: Duration::from_secs(5),
            output_format: format,
        };
        let mut out = Vec::new();
        let code = run_with_env(args, stdin, std::iter::empty(), &mut out).await;
        assert_eq!(code, EXIT_USAGE);
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        match format {
            OutputFormat::Json => {
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0]["v"], 1);
                assert_eq!(lines[0]["type"], "run_finished");
                assert_eq!(lines[0]["exit"], EXIT_USAGE);
                assert_eq!(lines[0]["text"], Value::Null);
            }
            OutputFormat::StreamJson => {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0]["type"], "error");
                assert_eq!(lines[0]["code"], "usage");
                assert_eq!(lines[0]["seq"], 0);
                assert_eq!(lines[1]["type"], "run_finished");
                assert_eq!(lines[1]["exit"], EXIT_USAGE);
                assert_eq!(lines[1]["seq"], 1);
            }
            OutputFormat::Text => unreachable!(),
        }
    }
}

#[tokio::test]
async fn timeout_fires_during_daemon_admission() {
    use futures::{SinkExt, StreamExt};

    let base = if cfg!(unix) {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = base.join(format!(
        "apx-pt-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let endpoint = apex_daemon::ipc::endpoint(&dir).unwrap();
    let mut listener = apex_daemon::ipc::listen(&endpoint).unwrap();

    // Fake daemon: replies to `hello` (for both backend::ensure probe and Client::connect),
    // then intentionally stalls `print_turn` to simulate slow admission / lock contention.
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok(stream) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (r, w) = apex_daemon::ipc::split(stream);
                let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
                while let Some(Ok(line)) = input.next().await {
                    let frame: Value = serde_json::from_str(&line).unwrap();
                    let cmd = frame["cmd"].as_str().unwrap_or("");
                    if cmd == "hello" {
                        let reply = json!({
                            "id": frame["id"],
                            "ok": {
                                "protocol": 1,
                                "boot_id": "test-boot",
                                "host_id": "test-host",
                                "last_seq": 0,
                                "resumed": false,
                                "capabilities": [],
                                "max_frame_bytes": apex_daemon::protocol::MAX_FRAME,
                            }
                        });
                        let _ = output.send(reply.to_string()).await;
                    } else if cmd == "print_turn" {
                        // Hold open longer than the CLI timeout.
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    }
                }
            });
        }
    });

    let args = PrintArgs {
        data: dir.clone(),
        connect_deck: true,
        prompt: Some("Hello".into()),
        agent: None,
        folder: Some(dir.clone()),
        thread: None,
        grant: None,
        allow: vec![],
        timeout: Duration::from_millis(80),
        output_format: OutputFormat::StreamJson,
    };

    let started = std::time::Instant::now();
    let mut out = Vec::new();
    let code = run_with_env(args, None, std::iter::empty(), &mut out).await;
    let elapsed = started.elapsed();

    server.abort();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(code, EXIT_TIMEOUT);
    assert!(
        elapsed < Duration::from_secs(2),
        "expected timeout during daemon admission, took {elapsed:?}"
    );
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["type"], "error");
    assert_eq!(lines[0]["code"], "timeout");
    assert_eq!(lines[1]["type"], "run_finished");
    assert_eq!(lines[1]["exit"], EXIT_TIMEOUT);
}

#[tokio::test]
async fn timeout_does_not_hang_when_stop_request_never_answers() {
    use futures::{SinkExt, StreamExt};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let base = if cfg!(unix) {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = base.join(format!(
        "apx-ps-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let endpoint = apex_daemon::ipc::endpoint(&dir).unwrap();
    let mut listener = apex_daemon::ipc::listen(&endpoint).unwrap();
    let saw_stop = Arc::new(AtomicBool::new(false));
    let saw_stop_server = Arc::clone(&saw_stop);
    let dir_str = dir.to_string_lossy().into_owned();

    // Fake daemon: acknowledges `print_turn` immediately, never completes the turn,
    // and intentionally stalls `room_stop_request` without answering.
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok(stream) = listener.accept().await else {
                break;
            };
            let saw_stop = Arc::clone(&saw_stop_server);
            let dir_str = dir_str.clone();
            tokio::spawn(async move {
                let (r, w) = apex_daemon::ipc::split(stream);
                let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
                while let Some(Ok(line)) = input.next().await {
                    let frame: Value = serde_json::from_str(&line).unwrap();
                    let cmd = frame["cmd"].as_str().unwrap_or("");
                    if cmd == "hello" {
                        let reply = json!({
                            "id": frame["id"],
                            "ok": {
                                "protocol": 1,
                                "boot_id": "test-boot",
                                "host_id": "test-host",
                                "last_seq": 0,
                                "resumed": false,
                                "capabilities": [],
                                "max_frame_bytes": apex_daemon::protocol::MAX_FRAME,
                            }
                        });
                        let _ = output.send(reply.to_string()).await;
                    } else if cmd == "print_turn" {
                        let run_id = frame["args"]["clientTurnId"]
                            .as_str()
                            .unwrap_or("run-1")
                            .to_string();
                        let reply = json!({
                            "id": frame["id"],
                            "ok": {
                                "runId": run_id,
                                "thread": "print-stalled",
                                "folder": dir_str,
                                "agent": "bot",
                                "agentName": "Bot",
                                "access": "read",
                                "grant": null,
                            }
                        });
                        let _ = output.send(reply.to_string()).await;
                    } else if cmd == "room_stop_request" {
                        saw_stop.store(true, Ordering::SeqCst);
                        // Intentionally never answer.
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    }
                }
            });
        }
    });

    let args = PrintArgs {
        data: dir.clone(),
        connect_deck: true,
        prompt: Some("Hello".into()),
        agent: None,
        folder: Some(dir.clone()),
        thread: None,
        grant: None,
        allow: vec![],
        timeout: Duration::from_millis(80),
        output_format: OutputFormat::StreamJson,
    };

    let started = std::time::Instant::now();
    let mut out = Vec::new();
    let code = run_with_env(args, None, std::iter::empty(), &mut out).await;
    let elapsed = started.elapsed();

    server.abort();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(code, EXIT_TIMEOUT);
    assert!(
        saw_stop.load(Ordering::SeqCst),
        "CLI should send room_stop_request when the turn times out"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "CLI must not hang when room_stop_request never answers, took {elapsed:?}"
    );
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["type"], "run_started");
    assert_eq!(lines[1]["type"], "error");
    assert_eq!(lines[1]["code"], "timeout");
    assert_eq!(lines[2]["type"], "run_finished");
    assert_eq!(lines[2]["exit"], EXIT_TIMEOUT);
}

#[tokio::test]
async fn timeout_before_ack_closes_daemon_connection_promptly() {
    use futures::{SinkExt, StreamExt};
    use tokio::sync::oneshot;

    let base = if cfg!(unix) {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = base.join(format!(
        "apx-pc-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let endpoint = apex_daemon::ipc::endpoint(&dir).unwrap();
    let mut listener = apex_daemon::ipc::listen(&endpoint).unwrap();
    let (eof_tx, eof_rx) = oneshot::channel::<()>();
    let eof_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(eof_tx)));

    // Fake daemon: replies to `hello`, receives `print_turn`, never replies,
    // and keeps reading until it observes EOF when the CLI drops its connection.
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok(stream) = listener.accept().await else {
                break;
            };
            let eof_tx = std::sync::Arc::clone(&eof_tx);
            tokio::spawn(async move {
                let (r, w) = apex_daemon::ipc::split(stream);
                let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
                let mut saw_print_turn = false;
                while let Some(Ok(line)) = input.next().await {
                    let frame: Value = serde_json::from_str(&line).unwrap();
                    let cmd = frame["cmd"].as_str().unwrap_or("");
                    if cmd == "hello" {
                        let reply = json!({
                            "id": frame["id"],
                            "ok": {
                                "protocol": 1,
                                "boot_id": "test-boot",
                                "host_id": "test-host",
                                "last_seq": 0,
                                "resumed": false,
                                "capabilities": [],
                                "max_frame_bytes": apex_daemon::protocol::MAX_FRAME,
                            }
                        });
                        let _ = output.send(reply.to_string()).await;
                    } else if cmd == "print_turn" {
                        saw_print_turn = true;
                        // Do not reply; keep reading so EOF is observed immediately
                        // when the CLI times out and closes the socket.
                    }
                }
                if saw_print_turn {
                    if let Some(tx) = eof_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                }
            });
        }
    });

    let args = PrintArgs {
        data: dir.clone(),
        connect_deck: true,
        prompt: Some("Should never start".into()),
        agent: None,
        folder: Some(dir.clone()),
        thread: None,
        grant: None,
        allow: vec![],
        timeout: Duration::from_millis(80),
        output_format: OutputFormat::StreamJson,
    };

    let mut out = Vec::new();
    let code = run_with_env(args, None, std::iter::empty(), &mut out).await;
    assert_eq!(code, EXIT_TIMEOUT);

    // Daemon must observe EOF promptly so `protocol::serve` cancels `SessionCancel`.
    tokio::time::timeout(Duration::from_secs(2), eof_rx)
        .await
        .expect("daemon should observe EOF promptly after pre-ack CLI timeout")
        .unwrap();

    server.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timeout_fires_while_piped_stdin_is_held_open() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let dir = std::env::temp_dir().join(format!(
        "apex-cli-stdin-timeout-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let bin = env!("CARGO_BIN_EXE_apex");
    for format in ["stream-json", "json"] {
        let mut cmd = Command::new(bin);
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        if let Some(home) = std::env::var_os("HOME") {
            cmd.env("HOME", home);
        }
        let mut child = cmd
            .args([
                "-p",
                "hi",
                "--timeout",
                "100ms",
                "--output-format",
                format,
                "--folder",
                dir.to_str().unwrap(),
                "--data-dir",
                dir.to_str().unwrap(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn apex binary");

        // Keep the piped stdin handle open for longer than `--timeout`.
        let _held_stdin = child.stdin.take().expect("piped stdin");
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("poll child") {
                break status;
            }
            if start.elapsed() > Duration::from_millis(800) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("apex -p ({format}) hung with open piped stdin past --timeout 100ms");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let elapsed = start.elapsed();
        drop(_held_stdin);

        assert_eq!(
            status.code(),
            Some(EXIT_TIMEOUT),
            "expected exit 30 for {format} (elapsed {elapsed:?})"
        );
        assert!(
            elapsed < Duration::from_millis(800),
            "apex -p ({format}) took {elapsed:?}, expected prompt timeout"
        );

        let mut stdout = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut stdout)
            .unwrap();
        let lines: Vec<Value> = stdout
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        if format == "stream-json" {
            assert_eq!(lines.len(), 2, "expected error + run_finished, got {lines:?}");
            assert_eq!(lines[0]["type"], "error");
            assert_eq!(lines[0]["code"], "timeout");
            assert_eq!(lines[1]["type"], "run_finished");
            assert_eq!(lines[1]["exit"], EXIT_TIMEOUT);
        } else {
            assert_eq!(lines.len(), 1, "expected single run_finished, got {lines:?}");
            assert_eq!(lines[0]["type"], "run_finished");
            assert_eq!(lines[0]["exit"], EXIT_TIMEOUT);
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn approval_stop_reports_exit_twenty_in_each_output_format() {
    use futures::{SinkExt, StreamExt};
    for format in [OutputFormat::Text, OutputFormat::Json, OutputFormat::StreamJson] {
        let base = if cfg!(unix) { PathBuf::from("/tmp") } else { std::env::temp_dir() };
        let data = base.join(format!("apx-as-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&data).unwrap();
        let endpoint = apex_daemon::ipc::endpoint(&data).unwrap();
        let mut listener = apex_daemon::ipc::listen(&endpoint).unwrap();
        let server = tokio::spawn(async move {
            loop {
                let stream = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let (r, w) = apex_daemon::ipc::split(stream);
                    let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
                    while let Some(Ok(line)) = input.next().await {
                        let req: Value = serde_json::from_str(&line).unwrap();
                        let run = &req["args"]["clientTurnId"];
                        let printing = req["cmd"] == "print_turn";
                        let reply = if printing {
                            json!({"runId":run,"thread":"t","folder":"/tmp","agent":"bot","agentName":"Bot","access":"read"})
                        } else {
                            json!({"protocol":1,"boot_id":"test","host_id":"test","last_seq":0,"resumed":false,"capabilities":[],"max_frame_bytes":apex_daemon::protocol::MAX_FRAME})
                        };
                        if output.send(json!({"id":req["id"],"ok":reply}).to_string()).await.is_err() { break; }
                        if printing {
                            for (seq, event) in [
                                json!({"type":"print_approval_required","action":{"kind":"edit","title":"Edit test.rs","detail":"+hello"}}),
                                json!({"type":"stopped"}),
                            ].into_iter().enumerate() {
                                let tagged = json!({"type":"voice_event","id":"bot","client_turn_id":run,"event":event});
                                output.send(json!({"seq":seq+1,"event":"room-event","payload":{"room":"t","event":tagged}}).to_string()).await.unwrap();
                            }
                        }
                    }
                });
            }
        });
        let mut output = Vec::new();
        let args = PrintArgs { data: data.clone(), connect_deck: true, prompt: Some("edit".into()), agent: None,
            folder: Some(data.clone()), thread: None, grant: None, allow: vec![], timeout: Duration::from_secs(3), output_format: format };
        let exit = run_with_env(args, None, std::iter::empty(), &mut output).await;
        server.abort();
        std::fs::remove_dir_all(data).unwrap();
        assert_eq!(exit, 20);
        if format == OutputFormat::Text {
            assert!(output.is_empty());
        } else {
            let events: Vec<Value> = std::str::from_utf8(&output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let end = events.last().unwrap();
            assert_eq!(end["type"], "run_finished");
            assert_eq!(end["exit"], 20);
            let approval = if format == OutputFormat::Json { &end["approval"] } else {
                assert_eq!(events.len(), 3);
                assert_eq!(events[1]["type"], "approval_required");
                &events[1]
            };
            assert_eq!(approval["thread"], "t");
            assert_eq!(approval["path"], "test.rs");
        }
    }
}

#[test]
fn grant_administration_is_separate_from_print_mode() {
    use apex_cli::args::{parse, Launch};
    use apex_cli::grants::Action;
    assert!(matches!(parse(["grants", "create"].map(String::from)), Ok(Launch::Grants { action: Action::Create, .. })));
    assert!(parse(["grants", "create", "-p", "approve"].map(String::from)).is_err());
    assert!(parse(["grants", "revoke"].map(String::from)).is_err());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_apex"))
        .args(["grants", "create"])
        .stdin(std::process::Stdio::null())
        .output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("interactive terminal"));
}

#[test]
fn scripted_management_requires_explicit_create_limits_and_rejects_use_credentials() {
    use apex_cli::args::{parse,Launch};
    let parse_args = |args: &[&str]| parse(args.iter().map(|s| s.to_string()));
    let create = ["grants","create","--yes","--provisioner","ci","--key","private-key","--folder","/work","--agent","bot","--allow","run:npm test","--expires","never","--max-runs","unlimited"];
    assert!(matches!(parse_args(&create), Ok(Launch::Grants { options, .. }) if options.yes && options.allow == ["run:npm test"]));
    assert!(parse_args(&create[..create.len()-2]).is_err());
    assert!(parse_args(&["grants","revoke","id","--grant","use-only","--yes"]).is_err());
    assert!(parse_args(&["grants","revoke","id","--yes","--key","private-key","--provisioner","ci"]).is_ok());
    assert!(parse_args(&["-p","prompt","--yes"]).is_err());
}
