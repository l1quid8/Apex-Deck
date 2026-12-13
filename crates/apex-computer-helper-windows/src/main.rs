//! One binary, two roles.
//!
//! * `apex-computer-helper-windows --helper` starts the tray helper. It owns the
//!   control pipe, asks the user about each app, captures the screen and injects
//!   input.
//! * With **no arguments at all** it is the relay. The daemon starts it as the
//!   MCP server for one turn, exactly as the macOS helper is started: the launch
//!   contract is `{"command": <this exe>, "args": []}` and nothing else. It
//!   speaks MCP on stdin/stdout and forwards tool calls over the control pipe.
//!
//! The argument split is the whole point of the file, so it stays readable.

#[cfg(windows)]
mod auth;
#[cfg(windows)]
mod bootstrap;
#[cfg(windows)]
mod channel;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod protocol;
#[cfg(windows)]
mod relay;
#[cfg(windows)]
mod server;
#[cfg(windows)]
mod tools;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        // No arguments: the relay for one turn.
        None => relay::run(),
        // The long-lived tray helper that owns the pipe.
        Some("--helper") if args.len() == 1 => server::run(),
        Some("--version") if args.len() == 1 => {
            println!("apex-computer-helper-windows {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(other) => {
            eprintln!("apex-computer-helper-windows: unknown argument {other}");
            eprintln!("usage: apex-computer-helper-windows [--helper | --version]");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("apex-computer-helper-windows: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("apex-computer-helper-windows only runs on Windows");
    std::process::ExitCode::SUCCESS
}
