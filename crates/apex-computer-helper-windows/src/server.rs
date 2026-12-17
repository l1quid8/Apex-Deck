//! One process per registration. The main thread owns the daemon stream for
//! its entire lifetime. EOF or a protocol violation ends even a blocked prompt.
use crate::{bootstrap::Bootstrap, channel, native, pipe, protocol::*, relay, tools, tray};
use serde_json::{json, Value};
use std::{
    io::{self, BufReader},
    thread,
};

struct Turn {
    tooltip: String,
    thread: String,
    participant: String,
    read_only: bool,
    grants: native::Grants,
}

impl Turn {
    fn register(params: &Value, token: &str) -> io::Result<Self> {
        if params["turnToken"] != token || params["enabled"] != true {
            return Err(relay::denied());
        }
        let flag = |key: &str| params[key].as_bool().ok_or_else(relay::denied);
        let prompt_free = flag("promptFree")?;
        // The host owns both settings and only promptFree decides anything
        // here; skipAppPrompts rides along so the tray can mirror it.
        let _ = flag("skipAppPrompts")?;
        // Windows has no separate assistant grant, so this one stays false.
        if flag("assistantFullAccess")? {
            return Err(relay::denied());
        }
        let read_only = match params["effectiveAccess"].as_str() {
            Some("read") => true,
            Some("ask" | "edits" | "full") => false,
            _ => return Err(relay::denied()),
        };
        let id = |key: &str| {
            params[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(relay::denied)
        };
        let thread = id("threadId")?;
        let participant = id("participantId")?;
        let label = |key: &str, fallback: &str| {
            params[key]
                .as_str()
                .unwrap_or(fallback)
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>()
        };
        let requester = label("participantName", &participant);
        let room = label("threadName", &thread);
        let mut tooltip = format!("Apex Deck Computer Use ? {:.24} ? {:.24}", requester, room);
        // Say so on the icon when this turn will not ask for each app.
        if prompt_free {
            tooltip.push_str(" ? app prompts skipped");
        }
        let grants = native::Grants::new(read_only, prompt_free, requester, room);
        Ok(Self {
            tooltip,
            thread,
            participant,
            read_only,
            grants,
        })
    }

    fn serve(&mut self, connection: pipe::Connection, token: &str) -> io::Result<()> {
        let mut stream = BufReader::new(connection);
        relay::authenticate(&mut stream, token, &self.thread, &self.participant)?;
        while let Some(request) = frame(&mut stream, REQUEST_LINE_LIMIT)? {
            if request.get("id").is_none() {
                continue;
            }
            let response = tools::dispatch(&request, self.read_only, &mut self.grants);
            write_frame(stream.get_mut(), &response)?;
        }
        Ok(())
    }
}

pub fn run() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let expected = pipe::own_image()?.with_file_name(channel::DAEMON);
    let boot = Bootstrap::read_from(&mut input, channel::CHANNEL, &expected)
        .map_err(|_| relay::denied())?;
    pipe::verify_daemon(boot.daemon_pid, &expected)?;
    let request = required(&mut input)?;
    let id = &request["id"];
    let mut output = io::stdout();
    match request["method"].as_str() {
        Some("unified/status") => {
            let available = native::interactive_desktop();
            write_frame(
                &mut output,
                &result_reply(
                    id,
                    json!({"available":available,"platform":"windows","inputAvailable":available,"screenCaptureAccess":available}),
                ),
            )?;
            return Ok(());
        }
        Some("unified/register-turn") => {}
        _ => return Err(relay::denied()),
    }
    let mut turn = Turn::register(&request["params"], &boot.turn_token)?;
    let mut listener = pipe::Listener::bind(&channel::pipe_name(&boot.turn_token))?;
    let _tray = tray::start(std::mem::take(&mut turn.tooltip))?;
    thread::spawn(move || loop {
        match listener.accept() {
            Ok(connection) => {
                let _ = turn.serve(connection, &boot.turn_token);
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(_) => std::process::exit(1),
        }
    });
    write_frame(&mut output, &result_reply(id, json!({"registered":true})))?;
    // No other command may upgrade or rebind an existing registration.
    if frame(&mut input, REQUEST_LINE_LIMIT)?.is_some() {
        return Err(relay::denied());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_is_bound_and_never_allows_bypass() {
        let original = json!({"turnToken":"test","threadId":"t","participantId":"p","enabled":true,"effectiveAccess":"read","promptFree":false,"skipAppPrompts":false,"assistantFullAccess":false});
        assert!(Turn::register(&original, "test").unwrap().read_only);
        assert!(Turn::register(&original, "different").is_err());
        // Skip prompts and the Mac assistant flag may be true; nothing else may.
        for (key, ok) in [
            ("promptFree", true),
            ("skipAppPrompts", true),
            ("assistantFullAccess", false),
        ] {
            let mut params = original.clone();
            params["effectiveAccess"] = json!("full");
            params[key] = json!(true);
            assert_eq!(Turn::register(&params, "test").is_ok(), ok, "{key}");
        }
        // The helper carries the host's per-turn stamp into the grants verbatim.
        let mut skip = original.clone();
        skip["effectiveAccess"] = json!("full");
        skip["promptFree"] = json!(true);
        let turn = Turn::register(&skip, "test").unwrap();
        assert!(
            turn.grants.prompt_free(),
            "Skip turns take apps without a prompt"
        );
        assert!(!turn.read_only);
        let mut missing = original.clone();
        missing["promptFree"] = Value::Null;
        assert!(Turn::register(&missing, "test").is_err());
        for key in ["participantId", "threadId", "effectiveAccess", "enabled"] {
            let mut params = original.clone();
            params[key] = Value::Null;
            assert!(Turn::register(&params, "test").is_err());
        }
    }
}
