//! Shared, transport-independent transaction admission for the Windows service.
use crate::*;

pub fn transaction(
    journal: &Journal,
    key: &Ed25519KeyPair,
    folder: &str,
    request: &Value,
    ui: bool,
    daemon: bool,
) -> Result<(Journal, Signed), String> {
    // Windows journals and signing keys are partitioned by the kernel token SID.
    // Zero is the wire identity inside that SID namespace, never a caller UID.
    let uid = 0;
    if !ui && !daemon {
        return Err("Untrusted provenance peer".into());
    }
    let mut next = journal.clone();
    if request["op"] != "read" {
        next.compact_if_due(key, COMPACT_AT)?;
    }
    let nonce = request["nonce"].as_str().unwrap_or("");
    let payload = match request["op"].as_str() {
        Some("issue") => {
            let receipt = next.issue(uid, folder, request["command"].clone(), ui)?;
            json!({"domain":DOMAIN,"kind":"submission","receipt":receipt})
        }
        Some("read" | "write") if daemon => {
            if nonce.len() != 32 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("Invalid document challenge".into());
            }
            let name = request["name"].as_str().ok_or("Missing ledger name")?;
            let document = if request["op"] == "read" {
                next.read_document(uid, folder, name, true)?
            } else {
                next.write_document(
                    uid,
                    folder,
                    name,
                    request["expectedRevision"]
                        .as_u64()
                        .ok_or("Missing expected revision")?,
                    request["value"].clone(),
                    true,
                )?
            };
            json!({"domain":DOMAIN,"kind":"document","uid":uid,"dataDir":folder,"name":name,"nonce":nonce,"document":document})
        }
        Some("claim") if daemon => {
            let signed: Signed =
                serde_json::from_value(request["submission"].clone()).map_err(|e| e.to_string())?;
            let value = verify(key.public_key().as_ref(), &signed)?;
            if value["domain"] != DOMAIN || value["kind"] != "submission" {
                return Err("Not a submission receipt".into());
            }
            let receipt: Receipt =
                serde_json::from_value(value["receipt"].clone()).map_err(|e| e.to_string())?;
            next.claim(uid, folder, &receipt, nonce)?
        }
        Some("phone_claim") if daemon => next.claim_device_command(
            uid,
            folder,
            request["endpoint"].as_str().ok_or("Missing phone identity")?,
            request["session"].as_str().ok_or("Missing phone session")?,
            request["requestId"].as_u64().ok_or("Missing phone request ID")?,
            request["command"].clone(),
            request["assistantRoom"].as_bool().ok_or("Missing assistant scope")?,
            nonce,
            true,
        )?,
        Some("finish") if daemon => {
            if nonce.len() != 32 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("Invalid outcome challenge".into());
            }
            let id = request["key"].as_str().ok_or("Missing receipt key")?;
            let outcome = next.finish(uid, folder, id, request["outcome"].clone(), true)?;
            json!({"domain":DOMAIN,"kind":"outcome","key":id,"nonce":nonce,"outcome":outcome})
        }
        _ => return Err("Operation requires the pinned daemon".into()),
    };
    let signed = sign(key, &payload)?;
    if serde_json::to_vec(&signed)
        .map_err(|e| e.to_string())?
        .len()
        + 1
        > MAX_BYTES
    {
        return Err("Signed response exceeds framing limit".into());
    }
    // A read saves nothing, so the journal's size is no reason to refuse it.
    if request["op"] != "read" {
        fit(&mut next, key, JOURNAL_BYTES)?;
    }
    Ok((next, signed))
}
/// Compact below the usual number of entries when the file would be too large,
/// as the Mac and Linux broker does.
pub fn fit(next: &mut Journal, key: &Ed25519KeyPair, limit: usize) -> Result<(), String> {
    let size = |journal: &Journal| serde_json::to_vec(journal).map(|bytes| bytes.len()).map_err(|e| e.to_string());
    if size(next)? > limit {
        next.compact(key)?;
        if size(next)? > limit {
            return Err("Protected journal is full".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const FOLDER: &str = "C:/Users/test/AppData/Roaming/Apex Deck";
    #[test]
    fn windows_broker_requires_its_own_key_and_channel_domain() {
        let key = new_key().unwrap();
        let other_key = new_key().unwrap();
        let request = json!({"op":"issue","command":{"cmd":"room_create","args":{"id":"channel-test"},"provenanceRequestId":"channel-request"}});
        let (journal, issued) =
            transaction(&Journal::new(), &key, FOLDER, &request, true, false).unwrap();
        let claim = |signed: &Signed| {
            let request = json!({"op":"claim","submission":signed,"nonce":"ab".repeat(16)});
            transaction(&journal, &key, FOLDER, &request, false, true)
        };
        let mut payload = verify(key.public_key().as_ref(), &issued).unwrap();
        assert_eq!(payload["domain"], DOMAIN);
        let other_signature = sign(&other_key, &payload).unwrap();
        assert_eq!(claim(&other_signature).unwrap_err(), "Invalid provenance signature");

        let table: Value =
            serde_json::from_str(include_str!("../../../desktop/channels.json")).unwrap();
        let other = if channel::NIGHTLY { "stable" } else { "nightly" };
        payload["domain"] = table[other]["DOMAIN"].clone();
        let other_domain = sign(&key, &payload).unwrap();
        assert_eq!(claim(&other_domain).unwrap_err(), "Not a submission receipt");
        assert!(claim(&issued).is_ok());
    }

    #[test]
    fn a_journal_that_is_too_large_compacts_with_few_entries() {
        let key = new_key().unwrap();
        let nonce = "ab".repeat(16);
        let mut journal = Journal::new();
        let mut used = Vec::new();
        for i in 0..20 {
            let command = json!({"cmd":"room_post","args":{"id":"r","text":"x".repeat(2000)},"provenanceRequestId":format!("p{i}")});
            let receipt = journal.issue(0, FOLDER, command, true).unwrap();
            // The last one still waits, and stays.
            if i < 19 {
                journal.claim(0, FOLDER, &receipt, &nonce).unwrap();
                journal.finish(0, FOLDER, &receipt.key, json!({"status":"succeeded"}), true).unwrap();
            }
            used.push(receipt);
        }
        let full = serde_json::to_vec(&journal).unwrap().len();
        let mut roomy = journal.clone();
        fit(&mut roomy, &key, full).unwrap();
        assert_eq!(serde_json::to_vec(&roomy).unwrap().len(), full, "left alone while it fits");
        fit(&mut journal, &key, full - 1).unwrap();
        assert!(serde_json::to_vec(&journal).unwrap().len() < full / 4);
        let waiting = used.pop().unwrap();
        for receipt in &used {
            assert!(journal.claim(0, FOLDER, receipt, &nonce).unwrap_err().contains("already consumed"));
        }
        journal.claim(0, FOLDER, &waiting, &nonce).unwrap();
        assert_eq!(fit(&mut journal, &key, 100).unwrap_err(), "Protected journal is full");
    }

    #[test]
    fn windows_ui_receipt_is_claimed_once_by_daemon_and_survives_reopen() {
        let key = new_key().unwrap();
        let command = json!({"cmd":"room_create","args":{"id":"win-room"},"provenanceRequestId":"win-request"});
        let request = json!({"op":"issue","command":command});
        let (journal, signed) =
            transaction(&Journal::new(), &key, FOLDER, &request, true, false).unwrap();
        let restored = Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            key.public_key().as_ref(),
        )
        .unwrap();
        let claim = json!({"op":"claim","submission":signed,"nonce":"ab".repeat(16)});
        assert!(transaction(&restored, &key, FOLDER, &claim, true, false).is_err());
        assert!(transaction(&restored, &key, "C:/other", &claim, false, true).is_err());
        let (claimed, ack) = transaction(&restored, &key, FOLDER, &claim, false, true).unwrap();
        assert_eq!(
            verify(key.public_key().as_ref(), &ack).unwrap()["receipt"]["command"],
            command
        );
        assert!(transaction(&claimed, &key, FOLDER, &claim, false, true).is_err());
        assert!(transaction(&Journal::new(), &key, FOLDER, &request, false, true).is_err());
        assert!(transaction(&Journal::new(), &key, FOLDER, &request, false, false).is_err());
    }
    #[test]
    fn windows_phone_claim_checks_protected_grant_and_is_daemon_only() {
        let key = new_key().unwrap();
        let endpoint = "ab".repeat(32);
        let session = "cd".repeat(16);
        let grant = json!({"op":"write","name":"devices.json","nonce":"ab".repeat(16),"expectedRevision":0,
            "value":{"version":1,"devices":[{"endpointId":endpoint}],"revoked":[]}});
        let (journal, _) = transaction(&Journal::new(), &key, FOLDER, &grant, false, true).unwrap();
        let command = json!({"cmd":"room_create","args":{"id":"phone-room"}});
        let claim = json!({"op":"phone_claim","endpoint":endpoint,"session":session,"requestId":7,
            "command":command,"assistantRoom":false,"nonce":"ef".repeat(16)});
        assert!(transaction(&journal, &key, FOLDER, &claim, true, false).is_err());
        assert!(transaction(&Journal::new(), &key, FOLDER, &claim, false, true).is_err());
        let (claimed, ack) = transaction(&journal, &key, FOLDER, &claim, false, true).unwrap();
        let ack = verify(key.public_key().as_ref(), &ack).unwrap();
        assert_eq!(ack["kind"], "claim");
        assert_eq!(ack["receipt"]["uid"], 0);
        assert_eq!(ack["receipt"]["command"], crate::phone_command(&endpoint, &session, 7, command).unwrap());
        assert!(transaction(&claimed, &key, FOLDER, &claim, false, true).is_err());
    }
    #[test]
    fn windows_ledgers_require_daemon_and_compare_and_swap_revision() {
        let key = new_key().unwrap();
        let write = json!({"op":"write","name":"room-authority-v1.json","nonce":"ab".repeat(16),"expectedRevision":0,"value":{"rooms":[]}});
        assert!(transaction(&Journal::new(), &key, FOLDER, &write, true, false).is_err());
        let (journal, ack) =
            transaction(&Journal::new(), &key, FOLDER, &write, false, true).unwrap();
        assert_eq!(
            verify(key.public_key().as_ref(), &ack).unwrap()["document"]["revision"],
            1
        );
        assert!(transaction(&journal, &key, FOLDER, &write, false, true).is_err());
    }
}
