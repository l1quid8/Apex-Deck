//! Authorization for macOS CLI print-grant changes.
use crate::{verify, Journal, Signed};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn envelope(id: &str, uid: u32, data: &str, command: &Value, issued: u64) -> Value {
    json!({"domain":"apex.print-grant-management.v1","provisioner":id,"uid":uid,"dataDir":data,
           "command":command,"issuedAtMs":issued})
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Enrollment {
    public_key: String,
    uid: u32,
    data_dir: String,
    folder: String,
    agent: String,
    expires_at: Option<u64>,
    operations: Vec<Operation>,
    allow: Vec<String>,
    max_ttl_ms: Option<u64>,
    max_runs: Option<u64>,
    #[serde(default)]
    allow_never_expires: bool,
    #[serde(default)]
    allow_unlimited_runs: bool,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Create,
    Revoke,
}

impl Enrollment {
    pub fn authorize(
        &self,
        journal: &Journal,
        id: &str,
        uid: u32,
        data: &str,
        command: &Value,
        proof: &Signed,
        now: u64,
    ) -> Result<(), String> {
        if self.expires_at.is_some_and(|expiry| now >= expiry) {
            return Err("Management enrollment has expired.".into());
        }
        let key = STANDARD
            .decode(&self.public_key)
            .map_err(|_| "Invalid enrollment key")?;
        let signed = verify(&key, proof)?;
        let issued = signed["issuedAtMs"]
            .as_u64()
            .ok_or("Missing signature time")?;
        if uid != self.uid
            || data != self.data_dir
            || now.abs_diff(issued) > 60_000
            || signed != envelope(id, uid, data, command, issued)
        {
            return Err("Management signature is stale or belongs to another request.".into());
        }
        let args = &command["args"];
        let ledger;
        let target = match command["cmd"].as_str() {
            Some("print_grant_create") if self.operations.contains(&Operation::Create) => args,
            Some("print_grant_revoke") if self.operations.contains(&Operation::Revoke) => {
                ledger = journal.read_document(uid, data, "print-grants-v1.json", true)?;
                ledger.value["grants"]
                    .get(args["id"].as_str().ok_or("Missing grant ID")?)
                    .ok_or("Unknown grant")?
            }
            _ => return Err("Provisioner lacks this operation.".into()),
        };
        if target["folder"] != self.folder || target["agent"] != self.agent {
            return Err("Grant falls outside enrolled workspace or agent.".into());
        }
        let scopes = target["allow"].as_array().ok_or("Missing grant scopes")?;
        if scopes.is_empty() || !scopes.iter().all(|s| self.allow.iter().any(|a| s == a)) {
            return Err("Grant scope exceeds management authority.".into());
        }
        fn limited(value: Option<&Value>, ceiling: Option<u64>, open: bool) -> bool {
            match value {
                Some(Value::Null) => open,
                Some(v) => v.as_u64().zip(ceiling).is_some_and(|(n, max)| n <= max),
                None => false,
            }
        }
        if !limited(
            target.get("expiresAt"),
            self.max_ttl_ms.map(|ttl| now.saturating_add(ttl)),
            self.allow_never_expires,
        ) || !limited(
            target.get("maxRuns"),
            self.max_runs,
            self.allow_unlimited_runs,
        ) {
            return Err("Grant lifetime or run count exceeds management authority.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{new_key, sign};
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn enrollment(key: &Ed25519KeyPair, op: &str) -> Enrollment {
        serde_json::from_value(json!({
            "publicKey":STANDARD.encode(key.public_key().as_ref()),"uid":501,
            "dataDir":"/data","folder":"/work","agent":"bot","operations":[op],
            "allow":["run:npm test"],"maxTtlMs":5000,"maxRuns":3
        }))
        .unwrap()
    }

    fn create() -> Value {
        json!({"cmd":"print_grant_create","provenanceRequestId":"once","args":{
            "folder":"/work","agent":"bot","allow":["run:npm test"],"profileKey":"abc",
            "expiresAt":5000,"maxRuns":2
        }})
    }

    fn check(
        policy: &Enrollment,
        key: &Ed25519KeyPair,
        journal: &Journal,
        command: &Value,
    ) -> Result<(), String> {
        let proof = sign(key, &envelope("ci", 501, "/data", command, 1000))?;
        policy.authorize(journal, "ci", 501, "/data", command, &proof, 1000)
    }

    #[test]
    fn creation_requires_a_bound_signature_and_independent_limits() {
        let key = new_key().unwrap();
        let mut policy = enrollment(&key, "create");
        let journal = Journal::new();
        let command = create();
        check(&policy, &key, &journal, &command).unwrap();
        assert!(check(&policy, &new_key().unwrap(), &journal, &command).is_err());
        let proof = sign(&key, &envelope("ci", 501, "/data", &command, 1000)).unwrap();
        assert!(policy
            .authorize(&journal, "ci", 501, "/data", &command, &proof, 62000)
            .is_err());
        assert!(policy
            .authorize(&journal, "ci", 502, "/data", &command, &proof, 1000)
            .is_err());
        assert!(policy
            .authorize(&journal, "ci", 501, "/other", &command, &proof, 1000)
            .is_err());
        for (field, value) in [
            ("folder", json!("/other")),
            ("agent", json!("other")),
            ("allow", json!(["full"])),
            ("maxRuns", json!(4)),
            ("expiresAt", json!(6001)),
            ("expiresAt", Value::Null),
            ("maxRuns", Value::Null),
        ] {
            let mut altered = command.clone();
            altered["args"][field] = value;
            assert!(check(&policy, &key, &journal, &altered).is_err(), "{field}");
        }
        assert!(policy
            .authorize(&journal, "other", 501, "/data", &command, &proof, 1000)
            .is_err());
        policy.expires_at = Some(1000);
        assert!(check(&policy, &key, &journal, &command).is_err());
        policy.expires_at = None;
        let mut open = command.clone();
        open["args"]["maxRuns"] = Value::Null;
        policy.allow_unlimited_runs = true;
        check(&policy, &key, &journal, &open).unwrap();
        open["args"]["expiresAt"] = Value::Null;
        assert!(check(&policy, &key, &journal, &open).is_err());
        policy.allow_never_expires = true;
        check(&policy, &key, &journal, &open).unwrap();
        assert!(policy
            .authorize(&journal, "ci", 501, "/data", &open, &proof, 1000)
            .is_err());
    }

    #[test]
    fn revoke_checks_stored_grant_and_separate_permission() {
        let key = new_key().unwrap();
        let policy = enrollment(&key, "revoke");
        let mut journal = Journal::new();
        let create = create();
        let mut other = create["args"].clone();
        other["folder"] = json!("/other");
        journal
            .write_document(
                501,
                "/data",
                "print-grants-v1.json",
                0,
                json!({"version":1,"grants":{"mine":create["args"],"other":other}}),
                true,
            )
            .unwrap();
        assert!(check(&policy, &key, &journal, &create).is_err());
        let mut command =
            json!({"cmd":"print_grant_revoke","provenanceRequestId":"once","args":{"id":"mine"}});
        check(&policy, &key, &journal, &command).unwrap();
        assert!(check(&enrollment(&key, "create"), &key, &journal, &command).is_err());
        for id in ["other", "missing"] {
            command["args"]["id"] = json!(id);
            assert!(check(&policy, &key, &journal, &command).is_err());
        }
    }
}
