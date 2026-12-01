//! Interactive administration of signed print grants.
use crate::{args::Args, client::Client, controller::execute};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    List,
    Keygen,
    Create,
    Revoke(String),
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub yes: bool,
    pub provisioner: Option<String>,
    pub key: Option<std::path::PathBuf>,
    pub agent: Option<String>,
    pub folder: Option<std::path::PathBuf>,
    pub allow: Vec<String>,
    pub expires: Option<String>,
    pub max_runs: Option<String>,
}

impl Options {
    pub fn validate(&self, action: &Action) -> Result<(), String> {
        if *action == Action::Keygen {
            if self.key.is_none()
                || *self
                    != (Self {
                        key: self.key.clone(),
                        ..Self::default()
                    })
            {
                return Err("Usage: apex grants keygen --key <new-file>".into());
            }
        } else if *action == Action::List && *self != Self::default() {
            return Err("Grant list takes no management options.".into());
        } else if *action == Action::Create
            && self.yes
            && (self.folder.is_none()
                || self.agent.is_none()
                || self.allow.is_empty()
                || self.expires.is_none()
                || self.max_runs.is_none())
        {
            return Err(
                "Scripted creation requires --folder, --agent, --allow, --expires and --max-runs."
                    .into(),
            );
        } else if matches!(action, Action::Revoke(_))
            && (self.expires.is_some() || self.max_runs.is_some())
        {
            return Err("Grant limits apply only to create.".into());
        }
        Ok(())
    }
}

fn field(value: Option<String>, label: &str) -> Result<String, String> {
    match value {
        Some(v) => Ok(v),
        None => read(label),
    }
}

fn print_result(json: String) {
    use std::io::IsTerminal;
    if io::stdout().is_terminal() {
        println!("{}", terminal_text(&json));
    } else {
        println!("{json}");
    }
}

fn confirmed(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "yes" | "y")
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

fn create_payload(profiles: &[Value], options: Options) -> Result<Value, String> {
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
    for profile in eligible.iter().filter(|_| options.agent.is_none()) {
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
    let id = field(options.agent, "Agent ID?")?;
    let profile = eligible
        .into_iter()
        .find(|p| p["id"].as_str() == Some(&id))
        .ok_or("Choose a listed agent ID.")?;
    let folder = match options.folder {
        Some(f) => f,
        None => read("Workspace folder?")?.into(),
    }
    .canonicalize()
    .map_err(|e| e.to_string())?;
    let mut rules = options.allow;
    if rules.is_empty() {
        loop {
            let rule = read("Scope (edit:<glob>, run:<command>, or full), blank to finish?")?;
            if rule.is_empty() {
                break;
            }
            rules.push(rule);
        }
    }
    apex_core::PrintScope::parse(&rules)?;
    let expiry = field(options.expires, "Expires in (e.g. 7h), or 'never'?")?;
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
    let limit = field(
        options.max_runs,
        "Maximum runs (positive integer), or 'unlimited'?",
    )?;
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

#[cfg(unix)]
fn keygen(path: &std::path::Path) -> Result<(), String> {
    use base64::Engine;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::os::unix::fs::OpenOptionsExt;
    let doc = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(|_| "Cannot generate management key")?;
    let pair = Ed25519KeyPair::from_pkcs8(doc.as_ref()).map_err(|_| "Invalid management key")?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(doc.as_ref())
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref())
    );
    Ok(())
}

#[cfg(unix)]
pub(crate) fn management_request(
    id: String,
    path: &std::path::Path,
    data: &str,
    command: &Value,
) -> Result<Value, String> {
    use std::{
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 || meta.len() > 1024 {
        return Err("Management key must be a private regular file owned by this user.".into());
    }
    let mut bytes = Vec::new();
    file.take(1025)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let key = ring::signature::Ed25519KeyPair::from_pkcs8(&bytes)
        .map_err(|_| "Invalid management key")?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64;
    let proof = apex_provenance::sign(
        &key,
        &apex_provenance::provisioner::envelope(&id, uid, data, command, now),
    )?;
    Ok(
        json!({"op":"issue_grant_management","command":command,"dataDir":data,"provisioner":id,"proof":proof}),
    )
}

pub async fn run(args: Args, action: Action, options: Options) -> Result<(), String> {
    options.validate(&action)?;
    if action == Action::Create || matches!(action, Action::Revoke(_)) {
        if !options.yes {
            crate::authority::assert_trusted_startup()?;
        }
    }
    crate::authority::assert_trusted_environment()?;
    if action != Action::List && !cfg!(target_os = "macos") {
        return Err("CLI grant management requires the installed macOS broker.".into());
    }
    if action == Action::Keygen {
        #[cfg(unix)]
        return keygen(options.key.as_deref().ok_or("Missing --key")?);
    }
    let manager = options.provisioner.clone().zip(options.key.clone());
    if action != Action::List && manager.is_none() {
        return Err("Specify an enrolled --provisioner and its --key.".into());
    }
    crate::backend::ensure(&args).await?;
    let (client, _events, _) = Client::connect(&args.data, None).await?;
    let yes = options.yes;
    let (cmd, payload) = match action {
        Action::List | Action::Create => {
            let listing = execute(&client, &args.data, "print_grant_list", json!({})).await?;
            if action == Action::List {
                print_result(
                    serde_json::to_string_pretty(&listing["grants"]).map_err(|e| e.to_string())?,
                );
                return Ok(());
            }
            (
                "print_grant_create",
                create_payload(
                    listing["profiles"]
                        .as_array()
                        .ok_or("Missing grant profiles")?,
                    options,
                )?,
            )
        }
        Action::Revoke(id) => ("print_grant_revoke", json!({"id":id})),
        Action::Keygen => return Err("Key generation is unavailable.".into()),
    };
    if !yes {
        println!(
            "{} {}\n{}",
            cmd,
            terminal_text(&json!(args.data).to_string()),
            terminal_text(&serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?)
        );
        if let Some(scopes) = payload["allow"].as_array() {
            if scopes.iter().any(|s| s == "full") {
                println!("Full access permits commands and file changes anywhere this account has access.");
            } else if scopes
                .iter()
                .any(|s| s.as_str().is_some_and(|s| s.starts_with("run:")))
            {
                println!("Granted commands can access files available to this account outside the workspace.");
            }
        }
        if !confirmed(&read("Confirm [Yes/No]?")?) {
            return Err("Grant change cancelled.".into());
        }
    }
    #[cfg(unix)]
    {
        let frame = crate::authority::authorize_with_manager(
            json!({"cmd":cmd,"args":payload}),
            &args.data,
            manager,
        )
        .await?;
        let result = client
            .request(
                frame["cmd"].as_str().ok_or("Missing authorized command")?,
                frame["args"].clone(),
            )
            .await?;
        print_result(result.to_string());
        Ok(())
    }
    #[cfg(not(unix))]
    Err("CLI grant management is unavailable.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_confirmation_accepts_only_an_explicit_yes() {
        for answer in ["y", "YES", " Yes "] {
            assert!(confirmed(answer));
        }
        for answer in ["", "No", "n", "maybe", "yes please"] {
            assert!(!confirmed(answer));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scripted_request_round_trips_through_enrollment_and_single_use_broker_receipt() {
        use apex_provenance::{provisioner::Enrollment, Journal};
        use base64::Engine;
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let path = std::env::temp_dir().join(format!("apex-manager-{}", uuid::Uuid::new_v4()));
        keygen(&path).unwrap();
        assert!(keygen(&path).is_err());
        let key = Ed25519KeyPair::from_pkcs8(&std::fs::read(&path).unwrap()).unwrap();
        let uid = unsafe { libc::geteuid() };
        let policy: Enrollment = serde_json::from_value(json!({
          "publicKey":base64::engine::general_purpose::STANDARD.encode(key.public_key().as_ref()),
          "uid":uid,"dataDir":"/data","folder":std::env::temp_dir().canonicalize().unwrap(),"agent":"worker","operations":["create"],
          "allow":["run:npm test"],"maxRuns":1,"maxTtlMs":100000
        })).unwrap();
        let options = Options {
            yes: true,
            agent: Some("worker".into()),
            folder: Some(std::env::temp_dir()),
            allow: vec!["run:npm test".into()],
            expires: Some("1m".into()),
            max_runs: Some("1".into()),
            ..Options::default()
        };
        let profiles = [
            json!({"id":"worker","supported":true,"access":"ask","supportsNarrow":true,"profileKey":"abc"}),
        ];
        let payload = create_payload(&profiles, options).unwrap();
        let command =
            json!({"cmd":"print_grant_create","provenanceRequestId":"round-trip","args":payload});
        let req = management_request("ci".into(), &path, "/data", &command).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(req["op"], "issue_grant_management");
        let proof = serde_json::from_value(req["proof"].clone()).unwrap();
        let mut journal = Journal::new();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        policy
            .authorize(&journal, "ci", uid, "/data", &command, &proof, now)
            .unwrap();
        let receipt = journal.issue(uid, "/data", command, true).unwrap();
        journal.claim(uid, "/data", &receipt, &"a".repeat(32)).unwrap();
        assert!(journal.claim(uid, "/data", &receipt, &"b".repeat(32)).is_err());
    }
}
