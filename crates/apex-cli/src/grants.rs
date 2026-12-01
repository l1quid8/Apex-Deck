//! Interactive administration of signed print grants.
use crate::{args::Args, client::Client, controller::execute};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    List,
    Create,
    Revoke(String),
}

fn read(label: &str) -> Result<String, String> {
    print!("{label} ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Err("Input closed before confirmation.".into());
    }
    Ok(line.trim().into())
}

// Keep non-ASCII direction controls out of the trusted terminal confirmation.
fn terminal_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\n' || c.is_ascii_graphic() || c == ' ' {
            escaped.push(c);
        } else {
            escaped.extend(c.escape_unicode());
        }
    }
    escaped
}

fn create_payload(profiles: &[Value]) -> Result<Value, String> {
    let eligible: Vec<_> = profiles
        .iter()
        .filter(|p| {
            p["supported"] == true
                && p["access"] != "read"
                && (p["supportsNarrow"] == true || p["access"] == "full")
        })
        .collect();
    if eligible.is_empty() {
        return Err("No saved agent can enforce print grants at its current access.".into());
    }
    for profile in &eligible {
        let rules = if profile["supportsNarrow"] == true {
            "scoped actions"
        } else {
            "full grant only"
        };
        println!(
            "{} ({}; {rules})",
            terminal_text(&profile["id"].to_string()),
            profile["access"]
        );
    }
    let id = read("Agent ID?")?;
    let profile = eligible
        .into_iter()
        .find(|p| p["id"].as_str() == Some(&id))
        .ok_or("Choose a listed agent ID.")?;
    let folder = std::fs::canonicalize(read("Workspace folder?")?).map_err(|e| e.to_string())?;
    let mut rules = Vec::new();
    loop {
        let rule = read("Scope (edit:<glob>, run:<command>, or full), blank to finish?")?;
        if rule.is_empty() {
            break;
        }
        rules.push(rule);
    }
    apex_core::PrintScope::parse(&rules)?;
    let expiry = read("Expires in (e.g. 7h), or 'never'?")?;
    let expires_at = if expiry == "never" {
        None
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?;
        let at = now
            .checked_add(crate::args::parse_duration(&expiry)?)
            .ok_or("Expiry too large.")?;
        Some(u64::try_from(at.as_millis()).map_err(|_| "Expiry too large.")?)
    };
    let limit = read("Maximum runs (positive integer), or 'unlimited'?")?;
    let max_runs = if limit == "unlimited" {
        None
    } else {
        Some(
            limit
                .parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("Invalid run limit.")?,
        )
    };
    Ok(
        json!({"folder":folder, "agent":id, "profileKey":profile["profileKey"],
        "allow":rules, "expiresAt":expires_at, "maxRuns":max_runs}),
    )
}

pub async fn run(args: Args, action: Action) -> Result<(), String> {
    crate::authority::assert_trusted_startup()?;
    if !cfg!(target_os = "macos") && action != Action::List {
        return Err("Grant changes require the installed Deck UI on this platform.".into());
    }
    crate::backend::ensure(&args).await?;
    let (client, _events, _) = Client::connect(&args.data, None).await?;
    let listing = execute(&client, &args.data, "print_grant_list", json!({})).await?;
    let (cmd, payload) = match action {
        Action::List => {
            println!(
                "{}",
                terminal_text(
                    &serde_json::to_string_pretty(&listing["grants"]).map_err(|e| e.to_string())?
                )
            );
            return Ok(());
        }
        Action::Create => (
            "print_grant_create",
            create_payload(
                listing["profiles"]
                    .as_array()
                    .ok_or("Missing grant profiles.")?,
            )?,
        ),
        Action::Revoke(id) => ("print_grant_revoke", json!({"id":id})),
    };
    println!(
        "{cmd}\n{}",
        terminal_text(&serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?)
    );
    let result = execute(&client, &args.data, cmd, payload).await?;
    println!("{}", terminal_text(&result.to_string()));
    Ok(())
}

/// A signed executable running in a PTY can still have programmatic input.
/// Ask in the login session, binding the prompt to the exact broker payload.
#[cfg(target_os = "macos")]
pub(crate) fn confirm_signed_change(command: &Value, data_dir: &str) -> Result<(), String> {
    use core_foundation::{base::TCFType, string::CFString};
    use core_foundation_sys::user_notification::{
        kCFUserNotificationAlternateResponse, kCFUserNotificationCautionAlertLevel,
        CFUserNotificationDisplayAlert,
    };
    use std::ptr::null;

    let action = match command["cmd"].as_str() {
        Some("print_grant_create") => "Create grant",
        Some("print_grant_revoke") => "Revoke grant",
        _ => return Ok(()),
    };
    let payload = serde_json::to_string_pretty(&command["args"]).map_err(|e| e.to_string())?;
    let title = CFString::new("Apex CLI · Print grant");
    let mut detail = terminal_text(&format!(
        "Data directory: {}\n{payload}",
        json!(data_dir)
    ));
    if let Some(scopes) = command["args"]["allow"].as_array() {
        if scopes.iter().any(|rule| rule == "full") {
            detail.push_str("\n\nFull access lets the agent run commands and change files anywhere your account has access.");
        } else if scopes.iter().any(|rule| rule.as_str().is_some_and(|s| s.starts_with("run:"))) {
            detail.push_str("\n\nApproved commands start in this folder and can access other files available to your account.");
        }
    }
    let detail = CFString::new(&detail);
    let cancel = CFString::new("Cancel");
    let approve = CFString::new(action);
    let mut choice = 0;
    // The CoreFoundation values stay live for the synchronous call. Cancel is
    // the default button; timeout, dismissal and an unavailable GUI all refuse.
    let result = unsafe {
        CFUserNotificationDisplayAlert(
            120.0,
            kCFUserNotificationCautionAlertLevel,
            null(),
            null(),
            null(),
            title.as_concrete_TypeRef(),
            detail.as_concrete_TypeRef(),
            cancel.as_concrete_TypeRef(),
            approve.as_concrete_TypeRef(),
            null(),
            &mut choice,
        )
    };
    if result == 0 && choice == kCFUserNotificationAlternateResponse {
        Ok(())
    } else {
        Err("Print grant change was not confirmed on this Mac.".into())
    }
}
