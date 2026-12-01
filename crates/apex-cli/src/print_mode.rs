//! Unattended read-only print mode (`apex -p` / `apex --print`).

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use apex_core::work_steps::{StepKind, WorkStep};
use apex_core::{RoomEvent, Speaker};
use apex_host::print_mode::{parse_exit_error, PrintTurnStarted};
use serde_json::{json, Value};

use crate::args::{OutputFormat, PrintArgs};
use crate::client::Client;

pub const EXIT_OK: i32 = 0;
pub const EXIT_TURN_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_UNREACHABLE: i32 = 3;
pub const EXIT_AUTH: i32 = 4;
pub const EXIT_ACCESS_REFUSED: i32 = 10;
pub const EXIT_APPROVAL: i32 = 20;
pub const EXIT_TIMEOUT: i32 = 30;
pub const EXIT_INTERRUPTED: i32 = 130;

/// Combine piped stdin context (if any) with the prompt argument after `-p`.
/// Returns an error (exit 2) if neither provides non-blank content.
pub fn assemble_prompt(
    arg_prompt: Option<&str>,
    piped_stdin: Option<&str>,
) -> Result<String, String> {
    let prompt = arg_prompt.map(str::trim).filter(|s| !s.is_empty());
    let stdin = piped_stdin.map(str::trim).filter(|s| !s.is_empty());
    match (stdin, prompt) {
        (Some(ctx), Some(p)) => Ok(format!("{ctx}\n\n{p}")),
        (Some(ctx), None) => Ok(ctx.to_string()),
        (None, Some(p)) => Ok(p.to_string()),
        (None, None) => Err(
            "No prompt provided. Pass a prompt after -p or pipe input on stdin.".into(),
        ),
    }
}

fn spawn_piped_stdin_reader() -> Option<tokio::sync::oneshot::Receiver<Result<String, String>>> {
    if std::io::stdin().is_terminal() {
        return None;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let res = std::io::stdin()
            .read_to_string(&mut buf)
            .map(|_| buf)
            .map_err(|e| format!("Failed to read stdin: {e}"));
        let _ = tx.send(res);
    });
    Some(rx)
}

fn utc_timestamp_now() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (UTC Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub fn classify_failure_exit(error: &str) -> i32 {
    if let Some((code, _)) = parse_exit_error(error) {
        return code;
    }
    let lower = error.to_ascii_lowercase();
    if lower.contains("cannot enforce read access") {
        return EXIT_ACCESS_REFUSED;
    }
    if lower.contains("not signed in")
        || lower.contains("sign in")
        || lower.contains("sign-in")
        || lower.contains("unauthorized")
        || lower.contains("authentication")
        || lower.contains("api key")
        || lower.contains("out of quota")
        || lower.contains("quota exceeded")
        || lower.contains("insufficient_quota")
        || lower.contains("rate limit")
    {
        EXIT_AUTH
    } else {
        EXIT_TURN_FAILED
    }
}

pub struct EventWriter<W: Write> {
    out: W,
    format: OutputFormat,
    run_id: String,
    seq: u64,
    last_message: Option<String>,
    usage: Option<Value>,
    approval: Option<Value>,
}

impl<W: Write> EventWriter<W> {
    pub fn new(out: W, format: OutputFormat, run_id: String) -> Self {
        Self {
            out,
            format,
            run_id,
            seq: 0,
            last_message: None,
            usage: None,
            approval: None,
        }
    }

    pub fn set_run_id(&mut self, run_id: String) {
        self.run_id = run_id;
    }

    fn base_event(&mut self, event_type: &str) -> serde_json::Map<String, Value> {
        let seq = self.seq;
        self.seq += 1;
        let mut map = serde_json::Map::new();
        map.insert("v".into(), json!(1));
        map.insert("type".into(), json!(event_type));
        map.insert("run".into(), json!(self.run_id));
        map.insert("seq".into(), json!(seq));
        map.insert("ts".into(), json!(utc_timestamp_now()));
        map
    }

    fn write_json_line(&mut self, obj: Value) {
        if let Ok(line) = serde_json::to_string(&obj) {
            let _ = writeln!(self.out, "{line}");
            let _ = self.out.flush();
        }
    }

    pub fn emit_run_started(&mut self, started: &PrintTurnStarted) {
        if self.format != OutputFormat::StreamJson {
            return;
        }
        let mut map = self.base_event("run_started");
        map.insert("thread".into(), json!(started.thread));
        map.insert("folder".into(), json!(started.folder));
        map.insert("agent".into(), json!(started.agent));
        map.insert("access".into(), json!(started.access));
        map.insert("grant".into(), json!(started.grant));
        self.write_json_line(Value::Object(map));
    }

    pub fn emit_step(&mut self, step: &WorkStep) {
        if self.format != OutputFormat::StreamJson {
            return;
        }
        let mut map = self.base_event("step");
        map.insert("kind".into(), json!(step.kind));
        map.insert("summary".into(), json!(step.label));
        match step.kind {
            StepKind::Command => {
                if !step.detail.is_empty() {
                    map.insert("argv".into(), json!(step.detail));
                }
            }
            StepKind::Read | StepKind::Edit | StepKind::List | StepKind::Search => {
                if !step.detail.is_empty() {
                    map.insert("path".into(), json!(step.detail));
                }
            }
            _ => {}
        }
        self.write_json_line(Value::Object(map));
    }

    pub fn emit_message(&mut self, text: &str) {
        self.last_message = Some(text.to_string());
        if self.format != OutputFormat::StreamJson {
            return;
        }
        let mut map = self.base_event("message");
        map.insert("text".into(), json!(text));
        self.write_json_line(Value::Object(map));
    }

    pub fn record_usage(
        &mut self,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        cached_input_tokens: Option<u64>,
        cost_micros: Option<u64>,
        cost_estimated: bool,
    ) {
        self.usage = Some(json!({
            "inputTokens": input_tokens,
            "outputTokens": output_tokens,
            "cachedInputTokens": cached_input_tokens,
            "costMicros": cost_micros,
            "costEstimated": cost_estimated,
        }));
    }

    pub fn emit_error(&mut self, code: &str, message: &str) {
        if self.format == OutputFormat::StreamJson {
            let mut map = self.base_event("error");
            map.insert("code".into(), json!(code));
            map.insert("message".into(), json!(message));
            self.write_json_line(Value::Object(map));
        }
    }

    pub fn approval_required(&mut self, thread: &str, action: &apex_core::ProposedAction) {
        use apex_core::ActionKind;
        let mut payload = serde_json::Map::new();
        payload.insert("thread".into(), json!(thread));
        payload.insert("tool".into(), json!(action.kind));
        payload.insert("reason".into(), json!(action.title));
        payload.insert("detail".into(), json!(action.detail));
        match action.kind {
            ActionKind::Command => {
                // Providers may supply shell source instead of a structured argv.
                if let Ok(argv) = serde_json::from_str::<Vec<String>>(&action.detail) {
                    payload.insert("argv".into(), json!(argv));
                } else {
                    payload.insert("command".into(), json!(action.detail));
                }
            }
            ActionKind::Edit => {
                if let Some(path) = action.title.strip_prefix("Edit ").or_else(|| action.title.strip_prefix("Write ")) {
                    let multiple = path.strip_suffix(" files").is_some_and(|n| n.parse::<usize>().is_ok());
                    if path != "files" && !multiple {
                        payload.insert("path".into(), json!(path));
                    }
                }
            }
            _ => {}
        }
        if self.format == OutputFormat::StreamJson {
            let mut map = self.base_event("approval_required");
            map.extend(payload.clone());
            self.write_json_line(Value::Object(map));
        }
        self.approval = Some(Value::Object(payload));
    }

    pub fn finish(&mut self, exit: i32, reason: &str) {
        match self.format {
            OutputFormat::Text => {
                if exit == EXIT_OK {
                    if let Some(text) = &self.last_message {
                        let _ = write!(self.out, "{text}");
                        if !text.ends_with('\n') {
                            let _ = writeln!(self.out);
                        }
                        let _ = self.out.flush();
                    }
                } else {
                    eprintln!("apex: {}", crate::input::clean(reason));
                }
            }
            OutputFormat::Json => {
                let mut map = self.base_event("run_finished");
                map.insert("exit".into(), json!(exit));
                map.insert("reason".into(), json!(reason));
                map.insert("usage".into(), self.usage.clone().unwrap_or(Value::Null));
                map.insert("text".into(), json!(self.last_message));
                map.insert("approval".into(), json!(self.approval));
                self.write_json_line(Value::Object(map));
            }
            OutputFormat::StreamJson => {
                let mut map = self.base_event("run_finished");
                map.insert("exit".into(), json!(exit));
                map.insert("reason".into(), json!(reason));
                map.insert("usage".into(), self.usage.clone().unwrap_or(Value::Null));
                self.write_json_line(Value::Object(map));
            }
        }
    }
}

fn resolve_folder(folder: Option<&PathBuf>) -> Result<String, String> {
    let path = match folder {
        Some(p) if p.is_absolute() => p.clone(),
        Some(p) => std::env::current_dir()
            .map_err(|e| format!("Cannot determine current directory: {e}"))?
            .join(p),
        None => std::env::current_dir()
            .map_err(|e| format!("Cannot determine current directory: {e}"))?,
    };
    let canon = std::fs::canonicalize(&path)
        .map_err(|e| format!("Folder '{}' is not accessible: {e}", path.display()))?;
    if !canon.is_dir() {
        return Err(format!("'{}' is not a directory.", canon.display()));
    }
    canon
        .to_str()
        .map(str::to_string)
        .ok_or_else(|| "Folder path is not valid UTF-8.".to_string())
}

async fn wait_interrupt() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

const STOP_REQUEST_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

async fn stop_turn(client: &Client, started: &PrintTurnStarted) {
    let req = client.request(
        "room_stop_request",
        json!({
            "id": started.thread,
            "participant": started.agent,
            "clientTurnId": started.run_id,
        }),
    );
    let _ = tokio::time::timeout(STOP_REQUEST_GRACE, req).await;
}

fn fail_run<W: Write>(
    writer: &mut EventWriter<W>,
    err_code: &str,
    exit: i32,
    message: &str,
) -> i32 {
    writer.emit_error(err_code, message);
    writer.finish(exit, message);
    exit
}

pub async fn run(args: PrintArgs) -> i32 {
    let mut stdout = std::io::stdout();
    let deadline_at = tokio::time::Instant::now() + args.timeout;
    let stdin_rx = spawn_piped_stdin_reader();
    run_inner(args, StdinSource::Async(stdin_rx), std::env::vars(), deadline_at, &mut stdout).await
}

pub async fn run_with_io(
    args: PrintArgs,
    piped_stdin: Option<String>,
    out: &mut impl Write,
) -> i32 {
    run_with_env(args, piped_stdin, std::env::vars(), out).await
}

pub async fn run_with_env(
    args: PrintArgs,
    piped_stdin: Option<String>,
    env_vars: impl IntoIterator<Item = (String, String)>,
    out: &mut impl Write,
) -> i32 {
    let deadline_at = tokio::time::Instant::now() + args.timeout;
    run_inner(args, StdinSource::Ready(piped_stdin), env_vars, deadline_at, out).await
}

enum StdinSource {
    Ready(Option<String>),
    Async(Option<tokio::sync::oneshot::Receiver<Result<String, String>>>),
}

async fn run_inner(
    args: PrintArgs,
    stdin_source: StdinSource,
    env_vars: impl IntoIterator<Item = (String, String)>,
    deadline_at: tokio::time::Instant,
    out: &mut impl Write,
) -> i32 {
    let run_id = format!("print-{}", uuid::Uuid::new_v4().simple());
    let mut writer = EventWriter::new(out, args.output_format, run_id.clone());

    if let Err(e) = crate::authority::check_environment(env_vars) {
        return fail_run(&mut writer, "refused", EXIT_ACCESS_REFUSED, &e);
    }

    // Start the run deadline before stdin reading, daemon startup, connection, and turn admission.
    let deadline = tokio::time::sleep_until(deadline_at);
    tokio::pin!(deadline);

    let piped_stdin = match stdin_source {
        StdinSource::Ready(s) => s,
        StdinSource::Async(None) => None,
        StdinSource::Async(Some(rx)) => {
            tokio::select! {
                res = rx => match res {
                    Ok(Ok(s)) => Some(s),
                    Ok(Err(e)) => return fail_run(&mut writer, "usage", EXIT_USAGE, &e),
                    Err(_) => return fail_run(&mut writer, "usage", EXIT_USAGE, "Failed to read stdin."),
                },
                _ = &mut deadline => {
                    return fail_run(
                        &mut writer,
                        "timeout",
                        EXIT_TIMEOUT,
                        "Time limit reached while reading stdin.",
                    );
                }
                _ = wait_interrupt() => {
                    return fail_run(
                        &mut writer,
                        "interrupted",
                        EXIT_INTERRUPTED,
                        "Interrupted while reading stdin.",
                    );
                }
            }
        }
    };

    let prompt = match assemble_prompt(args.prompt.as_deref(), piped_stdin.as_deref()) {
        Ok(p) => p,
        Err(e) => return fail_run(&mut writer, "usage", EXIT_USAGE, &e),
    };

    let folder = match resolve_folder(args.folder.as_ref()) {
        Ok(f) => f,
        Err(e) => return fail_run(&mut writer, "usage", EXIT_USAGE, &e),
    };

    let backend_args = args.backend_args();
    let ensured = tokio::select! {
        res = crate::backend::ensure(&backend_args) => res,
        _ = &mut deadline => {
            return fail_run(
                &mut writer,
                "timeout",
                EXIT_TIMEOUT,
                "Time limit reached before connecting to Deck.",
            );
        }
        _ = wait_interrupt() => {
            return fail_run(
                &mut writer,
                "interrupted",
                EXIT_INTERRUPTED,
                "Interrupted before connecting to Deck.",
            );
        }
    };
    if let Err(e) = ensured {
        return fail_run(&mut writer, "unreachable", EXIT_UNREACHABLE, &e);
    }

    let connected = tokio::select! {
        res = Client::connect(&args.data, None) => res,
        _ = &mut deadline => {
            return fail_run(
                &mut writer,
                "timeout",
                EXIT_TIMEOUT,
                "Time limit reached while connecting to Deck.",
            );
        }
        _ = wait_interrupt() => {
            return fail_run(
                &mut writer,
                "interrupted",
                EXIT_INTERRUPTED,
                "Interrupted while connecting to Deck.",
            );
        }
    };
    let (client, mut events, _hello) = match connected {
        Ok(conn) => conn,
        Err(e) => return fail_run(&mut writer, "unreachable", EXIT_UNREACHABLE, &e),
    };

    let started_res = tokio::select! {
        res = client.request(
            "print_turn",
            json!({
                "folder": folder,
                "thread": args.thread,
                "agent": args.agent,
                "prompt": prompt,
                "grant": args.grant,
                "allow": args.allow,
                "clientTurnId": run_id,
            }),
        ) => res,
        _ = &mut deadline => {
            drop(events);
            drop(client);
            return fail_run(
                &mut writer,
                "timeout",
                EXIT_TIMEOUT,
                "Time limit reached while waiting for Deck to start the turn.",
            );
        }
        _ = wait_interrupt() => {
            drop(events);
            drop(client);
            return fail_run(
                &mut writer,
                "interrupted",
                EXIT_INTERRUPTED,
                "Interrupted while waiting for Deck to start the turn.",
            );
        }
    };
    let started_value = match started_res {
        Ok(v) => v,
        Err(e) => {
            let (code, message) = match parse_exit_error(&e) {
                Some((c, msg)) => (c, msg.to_string()),
                None => (EXIT_TURN_FAILED, e),
            };
            let err_code = match code {
                EXIT_USAGE => "usage",
                EXIT_AUTH => "auth",
                EXIT_ACCESS_REFUSED => "refused",
                _ => "failed",
            };
            return fail_run(&mut writer, err_code, code, &message);
        }
    };

    let started: PrintTurnStarted = match serde_json::from_value(started_value) {
        Ok(s) => s,
        Err(e) => {
            let msg = format!("Invalid print_turn response: {e}");
            return fail_run(&mut writer, "failed", EXIT_TURN_FAILED, &msg);
        }
    };

    writer.set_run_id(started.run_id.clone());
    writer.emit_run_started(&started);
    let mut passed = false;
    let mut failure = None;

    loop {
        tokio::select! {
            _ = &mut deadline => {
                tokio::select! {
                    _ = stop_turn(&client, &started) => {}
                    _ = wait_interrupt() => {}
                }
                drop(events);
                drop(client);
                let msg = "Time limit reached; turn stopped.";
                return fail_run(&mut writer, "timeout", EXIT_TIMEOUT, msg);
            }
            _ = wait_interrupt() => {
                stop_turn(&client, &started).await;
                drop(events);
                drop(client);
                let msg = "Interrupted; turn stopped.";
                return fail_run(&mut writer, "interrupted", EXIT_INTERRUPTED, msg);
            }
            maybe_frame = events.recv() => {
                let Some(frame) = maybe_frame else {
                    let msg = "Daemon disconnected before the turn finished.";
                    writer.emit_error("disconnected", msg);
                    writer.finish(EXIT_UNREACHABLE, msg);
                    return EXIT_UNREACHABLE;
                };
                if frame["event"].as_str() != Some("room-event") {
                    continue;
                }
                let payload = &frame["payload"];
                if payload["room"].as_str() != Some(started.thread.as_str()) {
                    continue;
                }
                let Ok(room_event) = serde_json::from_value::<RoomEvent>(payload["event"].clone()) else {
                    continue;
                };
                let RoomEvent::VoiceEvent { client_turn_id, event, .. } = room_event else {
                    continue;
                };
                if client_turn_id != started.run_id {
                    continue;
                }
                match *event {
                    RoomEvent::PrintApprovalRequired { action } => {
                        writer.approval_required(&started.thread, &action);
                    }
                    RoomEvent::WorkStep { step, .. } => {
                        writer.emit_step(&step);
                    }
                    RoomEvent::MessageAdded { message } => {
                        if matches!(message.speaker, Speaker::Bot(ref by) if by.as_str() == started.agent) {
                            writer.emit_message(&message.text);
                        }
                    }
                    RoomEvent::Usage {
                        input_tokens,
                        output_tokens,
                        cached_input_tokens,
                        cost_micros,
                        cost_estimated,
                        ..
                    } => {
                        writer.record_usage(
                            input_tokens,
                            output_tokens,
                            cached_input_tokens,
                            cost_micros,
                            cost_estimated,
                        );
                    }
                    RoomEvent::Failed { error, .. } => {
                        let code = classify_failure_exit(&error);
                        let err_kind = match code {
                            EXIT_AUTH => "auth",
                            EXIT_ACCESS_REFUSED => "refused",
                            EXIT_USAGE => "usage",
                            _ => "failed",
                        };
                        let clean_error = parse_exit_error(&error)
                            .map(|(_, msg)| msg)
                            .unwrap_or(&error);
                        failure = Some((err_kind, code, clean_error.to_string()));
                    }
                    RoomEvent::Passed { .. } => {
                        passed = true;
                    }
                    RoomEvent::Stopped | RoomEvent::Idle if writer.approval.is_some() && failure.is_none() => {
                        writer.finish(EXIT_APPROVAL, "Stopped: approval needed, no one to ask");
                        return EXIT_APPROVAL;
                    }
                    RoomEvent::Stopped if failure.is_some() => {
                        let (kind, code, msg) = failure.take().unwrap();
                        return fail_run(&mut writer, kind, code, &msg);
                    }
                    RoomEvent::Stopped => {
                        let msg = "Turn stopped.";
                        writer.emit_error("stopped", msg);
                        writer.finish(EXIT_INTERRUPTED, msg);
                        return EXIT_INTERRUPTED;
                    }
                    RoomEvent::Idle => {
                        if let Some((kind, code, msg)) = failure {
                            return fail_run(&mut writer, kind, code, &msg);
                        }
                        if !passed && writer.last_message.is_none() {
                            return fail_run(&mut writer, "failed", EXIT_TURN_FAILED, "Turn ended without a reply.");
                        }
                        writer.finish(EXIT_OK, if passed { "passed" } else { "completed" });
                        return EXIT_OK;
                    }
                    _ => {}
                }
            }
        }
    }
}
