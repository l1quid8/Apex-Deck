//! A print grant is a broker-held document scoped to the host user and data
//! directory. Only the signed create/revoke command paths administer it.
use crate::Host;
use apex_core::{Access, ParticipantConfig, PrintScope};
use apex_provenance::ProtectedDocument;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DOCUMENT: &str = "print-grants-v1.json";
pub const LINUX_UNAVAILABLE: &str =
    "Signed print grants are unavailable on Linux. Print turns can run with Read access.";
const LINUX_PRODUCTION: bool = cfg!(all(target_os = "linux", not(test)));

fn require_available() -> Result<(), String> {
    if LINUX_PRODUCTION {
        Err(LINUX_UNAVAILABLE.into())
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreatePrintGrant {
    pub folder: String,
    pub agent: String,
    pub profile_key: String,
    pub allow: Vec<String>,
    // Null is an explicit choice. Omitting either choice must fail closed.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schemars(schema_with = "nullable_limit")]
    pub expires_at: Option<u64>,
    #[serde(deserialize_with = "Option::deserialize")]
    #[schemars(schema_with = "nullable_limit")]
    pub max_runs: Option<u64>,
}

// A required property whose value may be null. Schemars' standard Option
// convention instead treats a missing property as an allowed default.
fn nullable_limit(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    generator.subschema_for::<Option<u64>>()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Grant {
    id: String,
    folder: PathBuf,
    agent: String,
    profile_key: String,
    access: Access,
    allow: Vec<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    expires_at: Option<u64>,
    #[serde(deserialize_with = "Option::deserialize")]
    max_runs: Option<u64>,
    uses: u64,
    revoked: bool,
    revoked_at: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    version: u8,
    grants: BTreeMap<String, Grant>,
}

pub(crate) struct PrintGrants {
    data: PathBuf,
}

fn now() -> Result<u64, String> {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "Invalid system clock")?
            .as_millis(),
    )
    .map_err(|_| "Invalid system clock".into())
}

fn profile_key(profile: &ParticipantConfig) -> Result<String, String> {
    let bytes = serde_json::to_vec(profile).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

impl Grant {
    fn matches_profile(&self, profile: &ParticipantConfig) -> Result<bool, String> {
        let mut identity = profile.clone();
        identity.access = self.access;
        Ok(profile_key(&identity)? == self.profile_key)
    }

    fn profile_status(&self, current: Option<&ParticipantConfig>) -> Result<&'static str, String> {
        let Some(profile) = current else { return Ok("missing"); };
        if !self.matches_profile(profile)? {
            return Ok("changed");
        }
        let Ok(scope) = PrintScope::parse(&self.allow) else { return Ok("unsupported"); };
        if !scope.supports(&profile.backend) {
            return Ok("unsupported");
        }
        if !scope.within_profile(profile.access) {
            return Ok("limited");
        }
        Ok("ready")
    }

    fn selection(
        &self,
        folder: &Path,
        profile: &ParticipantConfig,
        allow: &[String],
    ) -> Result<Vec<String>, String> {
        if self.revoked {
            return Err("Print grant was revoked.".into());
        }
        let current_time = now()?;
        if self
            .expires_at
            .is_some_and(|expires| expires <= current_time)
        {
            return Err("Print grant has expired.".into());
        }
        if self.max_runs.is_some_and(|max| self.uses >= max) {
            return Err("Print grant has no runs remaining.".into());
        }
        if self.folder != folder || self.agent != profile.id.as_str() {
            return Err("Print grant does not cover this folder and agent.".into());
        }
        // The saved profile may lower access independently. Check its current
        // ceiling and the signed ceiling below, and bind all other fields.
        if !self.matches_profile(profile)? {
            return Err("The agent configuration has changed since this grant was signed.".into());
        }
        let selected = if allow.is_empty() {
            &self.allow[..]
        } else {
            allow
        };
        if !self.allow.iter().any(|rule| rule == "full")
            && selected.iter().any(|rule| !self.allow.contains(rule))
        {
            return Err("The signed print grant does not cover the requested rules.".into());
        }
        let scope = PrintScope::parse(selected)?;
        if !scope.within_profile(self.access)
            || !scope.within_profile(profile.access)
            || !scope.supports(&profile.backend)
        {
            return Err("The signed agent profile cannot enforce the selected print rules.".into());
        }
        Ok(selected.to_vec())
    }
}

impl PrintGrants {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            data: data.to_owned(),
        }
    }

    fn document(&self, write: Option<(u64, Value)>) -> Result<ProtectedDocument, String> {
        #[cfg(test)]
        {
            fixture_document(&self.data, write)
        }
        #[cfg(not(test))]
        {
            // No user-owned file fallback, including on an unenrolled Linux
            // host or a development profile without protected provenance.
            apex_provenance::io::document(&self.data, DOCUMENT, write)
        }
    }

    fn read(&self) -> Result<(u64, Ledger), String> {
        let document = self.document(None)?;
        let ledger = if document.revision == 0 && document.value.is_null() {
            Ledger {
                version: 1,
                grants: BTreeMap::new(),
            }
        } else {
            let ledger: Ledger = serde_json::from_value(document.value)
                .map_err(|e| format!("Invalid protected print grant ledger: {e}"))?;
            if ledger.version != 1 {
                return Err("Unsupported print grant ledger version.".into());
            }
            ledger
        };
        Ok((document.revision, ledger))
    }

    fn update<T>(&self, apply: impl Fn(&mut Ledger) -> Result<T, String>) -> Result<T, String> {
        for _ in 0..64 {
            let (revision, mut ledger) = self.read()?;
            let result = apply(&mut ledger)?;
            let value = serde_json::to_value(ledger).map_err(|e| e.to_string())?;
            match self.document(Some((revision, value))) {
                Ok(_) => return Ok(result),
                Err(error) if error == apex_provenance::DOCUMENT_CHANGED => continue,
                Err(error) => return Err(error),
            }
        }
        Err("Print grant ledger is busy. Please retry.".into())
    }

    fn create(
        &self,
        input: CreatePrintGrant,
        profile: &ParticipantConfig,
    ) -> Result<Grant, String> {
        if profile.id.as_str() != input.agent || profile_key(profile)? != input.profile_key {
            return Err("The selected agent changed. Refresh before granting access.".into());
        }
        let folder = Path::new(&input.folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Err("Choose an existing absolute workspace directory.".into());
        }
        let canonical = folder.canonicalize().map_err(|e| e.to_string())?;
        if canonical != folder {
            return Err(format!(
                "Choose the canonical workspace directory: {}",
                canonical.display()
            ));
        }
        let scope = PrintScope::parse(&input.allow)?;
        if !scope.within_profile(profile.access) || !scope.supports(&profile.backend) {
            return Err(
                "The selected agent cannot enforce these print rules at its saved access level."
                    .into(),
            );
        }
        if input.max_runs == Some(0) {
            return Err("Choose at least one run or unlimited runs.".into());
        }
        let mut bytes = [0; 16];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| "Could not generate a print grant ID.")?;
        let id = format!(
            "g_{}",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let grant = Grant {
            id,
            folder: canonical,
            agent: input.agent,
            profile_key: input.profile_key,
            access: profile.access,
            allow: input.allow,
            expires_at: input.expires_at,
            max_runs: input.max_runs,
            uses: 0,
            revoked: false,
            revoked_at: None,
        };
        self.update(|ledger| {
            if let Some(expiry) = grant.expires_at {
                if expiry <= now()? {
                    return Err("Choose a future grant expiry.".into());
                }
            }
            match ledger.grants.entry(grant.id.clone()) {
                Entry::Vacant(slot) => {
                    slot.insert(grant.clone());
                    Ok(grant.clone())
                }
                Entry::Occupied(_) => Err("Print grant ID already exists.".into()),
            }
        })
    }

    pub(crate) fn revoke(&self, id: &str) -> Result<Grant, String> {
        self.update(|ledger| {
            let grant = ledger.grants.get_mut(id).ok_or("Unknown print grant.")?;
            grant.revoked = true;
            if grant.revoked_at.is_none() {
                grant.revoked_at = Some(now()?);
            }
            Ok(grant.clone())
        })
    }

    fn consume(
        &self,
        id: &str,
        folder: &Path,
        profile: &ParticipantConfig,
        allow: &[String],
        expected_scopes: &[String],
    ) -> Result<(), String> {
        self.update(|ledger| {
            let grant = ledger.grants.get_mut(id).ok_or("Unknown print grant.")?;
            if grant.selection(folder, profile, allow)? != expected_scopes {
                return Err("Print grant rules changed before the turn started.".into());
            }
            grant.uses = grant
                .uses
                .checked_add(1)
                .ok_or("Print grant run counter exhausted.")?;
            Ok(())
        })
    }
}

impl Host {
    pub(crate) fn print_grant_create(&self, input: CreatePrintGrant) -> Result<Grant, String> {
        require_available()?;
        let profile = self
            .chat_saved_profiles()?
            .into_iter()
            .find(|p| p.id.as_str() == input.agent)
            .ok_or("Unknown print grant agent. Refresh your saved profiles.")?;
        self.print_grants.create(input, &profile)
    }

    pub(crate) fn print_grant_list(&self) -> Result<Value, String> {
        if LINUX_PRODUCTION {
            // An unenrolled scope has no protected grant ledger. An enrolled
            // scope can still inspect and revoke any previously issued grants.
            let grants = if crate::authority_file::plain(&self.data_dir().join(DOCUMENT)) {
                Vec::new()
            } else {
                self.print_grants.read()?.1.grants.into_values().collect()
            };
            return Ok(
                json!({"grants":grants, "profiles":[], "unavailableReason":LINUX_UNAVAILABLE}),
            );
        }
        let (_, ledger) = self.print_grants.read()?;
        let saved_profiles = self.chat_saved_profiles()?;
        let grants = ledger.grants.into_values().map(|grant| {
            let current = saved_profiles.iter().find(|profile| profile.id.as_str() == grant.agent);
            let status = grant.profile_status(current)?;
            let mut value = serde_json::to_value(grant).map_err(|e| e.to_string())?;
            value["profileStatus"] = json!(status);
            Ok(value)
        }).collect::<Result<Vec<_>, String>>()?;
        let profiles = saved_profiles.into_iter().map(|p| {
            let full = p.access == Access::Full && PrintScope::supports_full(&p.backend);
            let edit = p.access != Access::Read && PrintScope::supports_narrow(&p.backend);
            let run = PrintScope::profile_allows_run(p.access) && PrintScope::supports_run(&p.backend);
            Ok(json!({"id":p.id, "name":p.display_name, "profileKey":profile_key(&p)?, "access":p.access,
                "supported": full || edit || run, "supportsNarrow":edit, "supportsRun":run, "supportsFull":full}))
        }).collect::<Result<Vec<_>, String>>()?;
        Ok(json!({"grants":grants, "profiles":profiles}))
    }

    pub(crate) fn print_grant_scopes(
        &self,
        id: &str,
        folder: &Path,
        profile: &ParticipantConfig,
        allow: &[String],
    ) -> Result<Vec<String>, String> {
        require_available()?;
        let (_, ledger) = self.print_grants.read()?;
        ledger
            .grants
            .get(id)
            .ok_or("Unknown print grant.")?
            .selection(folder, profile, allow)
    }

    pub(crate) fn consume_print_grant(
        &self,
        id: &str,
        folder: &Path,
        profile: &ParticipantConfig,
        allow: &[String],
        expected_scopes: &[String],
    ) -> Result<(), String> {
        require_available()?;
        self.store.with_current_print_profile(profile, || {
            self.print_grants
                .consume(id, folder, profile, allow, expected_scopes)
        })
    }
}

// Exercise the same broker CAS and scope partitioning in explicitly isolated
// tests. There is no runtime switch or disk path for installing a mock grant.
#[cfg(test)]
fn fixture_document(data: &Path, write: Option<(u64, Value)>) -> Result<ProtectedDocument, String> {
    use std::sync::{Mutex, OnceLock};
    static JOURNAL: OnceLock<Mutex<apex_provenance::Journal>> = OnceLock::new();
    let mut journal = JOURNAL
        .get_or_init(|| Mutex::new(apex_provenance::Journal::new()))
        .lock()
        .map_err(|_| "Fixture journal lock failed")?;
    #[cfg(windows)]
    let folder = apex_provenance::windows::folder(data)?;
    #[cfg(not(windows))]
    let folder = data
        .canonicalize()
        .map_err(|e| e.to_string())?
        .into_os_string()
        .into_string()
        .map_err(|_| "Invalid fixture folder")?;
    match write {
        Some((revision, value)) => {
            journal.write_document(0, &folder, DOCUMENT, revision, value, true)
        }
        None => journal.read_document(0, &folder, DOCUMENT, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use apex_core::{Backend, ParticipantId};
    use std::sync::{Arc, Barrier};

    fn profile() -> ParticipantConfig {
        let profile = apex_core::testing::ScriptedParticipant::new("bot", &["yes"]);
        let mut cfg = apex_core::Participant::config(&profile).clone();
        cfg.access = Access::Full;
        cfg
    }

    fn create_input(folder: &Path, profile: &ParticipantConfig) -> CreatePrintGrant {
        CreatePrintGrant {
            folder: folder.to_str().unwrap().into(),
            agent: profile.id.to_string(),
            profile_key: profile_key(profile).unwrap(),
            allow: vec!["edit:src/*.rs".into(), "edit:docs/*.md".into()],
            max_runs: None,
            expires_at: None,
        }
    }

    #[test]
    fn independent_expiry_and_run_limits_are_explicit_choices() {
        let args = json!({"folder":"/work","agent":"agent-1","profileKey":"binding","allow":["edit:src/*.rs"]});
        for (expiry, limit) in [
            (Value::Null, Value::Null),
            (json!(77), Value::Null),
            (Value::Null, json!(5)),
            (json!(77), json!(5)),
        ] {
            let mut complete = args.clone();
            complete["expiresAt"] = expiry;
            complete["maxRuns"] = limit;
            assert!(
                Command::from_json(json!({"cmd":"print_grant_create","args":complete})).is_ok()
            );
            for key in ["expiresAt", "maxRuns"] {
                let mut missing = complete.clone();
                missing.as_object_mut().unwrap().remove(key);
                assert!(
                    Command::from_json(json!({"cmd":"print_grant_create","args":missing})).is_err()
                );
            }
        }
    }

    #[tokio::test]
    async fn unsigned_administration_is_refused_at_host_entry_points() {
        let temp = tempfile::tempdir().unwrap();
        let host = crate::test_support::isolated_host_assuming_verified_ui(
            crate::HostPaths {
                data: temp.path().to_owned(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        for value in [
            json!({"cmd":"print_grant_create","args":{"folder":"/work","agent":"bot","profileKey":"key","allow":["full"],"expiresAt":null,"maxRuns":null}}),
            json!({"cmd":"print_grant_revoke","args":{"id":"g_a"}}),
        ] {
            let command = Command::from_json(value.clone()).unwrap();
            assert!(command.requires_provenance());
            assert!(!crate::local_linux_cli_surface(&command));
            assert!(host
                .call(command)
                .await
                .unwrap_err()
                .contains("protected provenance receipt"));
            assert!(host
                .call_from_confined_device(
                    value,
                    crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
                    "paired".into(), 1,
                    Arc::new(|| Ok(()))
                )
                .await
                .is_err());
        }
        assert!(host.print_grants.read().unwrap().1.grants.is_empty());
    }

    #[test]
    fn grant_binds_profile_workspace_and_scope_and_ignores_user_owned_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let store = PrintGrants::new(&root);
        std::fs::write(
            root.join(DOCUMENT),
            r#"{"version":1,"grants":{"forged":{}}}"#,
        )
        .unwrap();
        assert!(store.read().unwrap().1.grants.is_empty());
        let profile = profile();
        let mut input = create_input(&root, &profile);
        input.profile_key = "stale".into();
        assert!(store.create(input, &profile).is_err());
        let grant = store
            .create(create_input(&root, &profile), &profile)
            .unwrap();
        let narrow = vec!["edit:src/*.rs".into()];
        assert_eq!(grant.selection(&root, &profile, &narrow).unwrap(), narrow);
        assert!(grant.selection(&root, &profile, &["full".into()]).is_err());
        assert!(grant
            .selection(&root, &profile, &["run:npm install".into()])
            .is_err());
        assert!(grant.selection(&root.join("other"), &profile, &[]).is_err());
        let mut other = profile.clone();
        other.id = ParticipantId::new("another");
        assert!(grant.selection(&root, &other, &[]).is_err());
        let mut swapped = profile.clone();
        swapped.backend = Backend::Cli {
            program: "other".into(),
            args: vec![],
        };
        assert!(grant.selection(&root, &swapped, &[]).is_err());
        let mut changed = profile.clone();
        changed.persona.push_str("changed");
        assert!(grant.selection(&root, &changed, &[]).is_err());
        assert_eq!(grant.profile_status(Some(&changed)).unwrap(), "changed");
        assert_eq!(grant.profile_status(None).unwrap(), "missing");
        let mut edit_profile = profile.clone();
        edit_profile.access = Access::Edits;
        assert!(grant.selection(&root, &edit_profile, &[]).is_ok());
        assert_eq!(grant.profile_status(Some(&edit_profile)).unwrap(), "ready");
        let mut read_room = profile.clone();
        read_room.access = Access::Read;
        assert!(grant.selection(&root, &read_room, &narrow).is_err());
        assert_eq!(grant.profile_status(Some(&read_room)).unwrap(), "limited");
        let mut downgraded = profile.clone();
        downgraded.access = Access::Read;
        assert!(store
            .create(create_input(&root, &downgraded), &downgraded)
            .is_err());
        let expired = Grant {
            expires_at: Some(1),
            ..grant.clone()
        };
        assert!(expired.selection(&root, &profile, &narrow).is_err());
        let other_data = tempfile::tempdir().unwrap();
        assert!(PrintGrants::new(other_data.path())
            .consume(&grant.id, &root, &profile, &[], &grant.allow)
            .is_err());
        let revoked = store.revoke(&grant.id).unwrap();
        assert!(revoked.revoked_at.is_some());
        assert!(store
            .consume(&grant.id, &root, &profile, &[], &grant.allow)
            .is_err());
        assert_eq!(store.read().unwrap().1.grants[&grant.id].uses, 0);
    }

    #[test]
    fn consume_rechecks_the_live_saved_profile_after_a_downgrade() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().canonicalize().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let host = Host::new(
            crate::HostPaths {
                data: folder.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let granted = profile();
        host.session_save(json!({"version":1,"profiles":[granted]}))
            .unwrap();
        let grant = host
            .print_grants
            .create(create_input(&folder, &granted), &granted)
            .unwrap();
        let selected = host
            .print_grant_scopes(&grant.id, &folder, &granted, &[])
            .unwrap();
        let mut read_only = granted.clone();
        read_only.access = Access::Read;
        let mut session = host.session_load().unwrap().unwrap();
        session["profiles"] = json!([read_only]);
        host.session_save(session).unwrap();
        let result = host.consume_print_grant(&grant.id, &folder, &granted, &[], &selected);
        assert!(result.unwrap_err().contains("saved agent changed"));
        assert_eq!(
            host.print_grants.read().unwrap().1.grants[&grant.id].uses,
            0
        );
    }

    #[test]
    fn a_prepared_run_cannot_overwrite_a_concurrent_revocation() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let store = PrintGrants::new(&root);
        let profile = profile();
        let grant = store
            .create(create_input(&root, &profile), &profile)
            .unwrap();
        let (revision, mut stale) = store.read().unwrap();
        stale.grants.get_mut(&grant.id).unwrap().uses += 1;
        store.revoke(&grant.id).unwrap();
        assert_eq!(
            store.document(Some((revision, json!(stale)))).unwrap_err(),
            apex_provenance::DOCUMENT_CHANGED
        );
        assert!(store
            .consume(&grant.id, &root, &profile, &[], &grant.allow)
            .unwrap_err()
            .contains("revoked"));
        assert_eq!(store.read().unwrap().1.grants[&grant.id].uses, 0);
    }

    #[test]
    fn concurrent_consumers_count_committed_starts_and_respect_last_use() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let store = PrintGrants::new(&folder);
        let profile = profile();
        for limit in [Some(4), None] {
            let mut input = create_input(&folder, &profile);
            input.max_runs = limit;
            let grant = store.create(input, &profile).unwrap();
            let preflight = grant.selection(&folder, &profile, &[]).unwrap();
            assert!(store
                .consume(&grant.id, &folder, &profile, &[], &["full".into()])
                .is_err());
            let ready = Barrier::new(12);
            let results = std::thread::scope(|s| {
                let mut threads = vec![];
                for _ in 0..12 {
                    threads.push(s.spawn(|| {
                        ready.wait();
                        store.consume(&grant.id, &folder, &profile, &[], &preflight)
                    }));
                }
                threads
                    .into_iter()
                    .map(|t| t.join().unwrap())
                    .collect::<Vec<_>>()
            });
            let expected = limit.unwrap_or(12);
            assert_eq!(
                results.iter().filter(|r| r.is_ok()).count() as u64,
                expected
            );
            assert_eq!(store.read().unwrap().1.grants[&grant.id].uses, expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_alias_cannot_change_the_signed_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let link = folder.join("indirect");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        let store = PrintGrants::new(&folder);
        let profile = profile();
        assert!(store
            .create(create_input(&link, &profile), &profile)
            .is_err());
    }
}
