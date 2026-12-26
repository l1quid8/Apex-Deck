#[cfg(test)]
mod limit_probe {
    use super::*;
    const FOLDER: &str = "C:/Users/test/AppData/Roaming/Apex Deck";
    const NONCE: &str = "0123456789abcdef0123456789abcdef";
    fn post(id: &str) -> Value { json!({"cmd":"room_post","args":{"id":"room","text":"append a line of ordinary text"},"provenanceRequestId":id}) }
    #[test]
    fn probe() {
        let key = new_key().unwrap();
        let now = now_ms();
        let mut journal = Journal::new();
        let kept = journal.issue(0, FOLDER, post("kept"), true).unwrap();
        let fresh = journal.issue(0, FOLDER, post("fresh"), true).unwrap();
        journal.claim(0, FOLDER, &kept, NONCE).unwrap();
        for i in 0..COMPACT_AT {
            let command = post(&format!("live-{i}"));
            let id = command_key(0, FOLDER, &command).unwrap();
            journal.entries.insert(id.clone(), Entry { receipt: Receipt { uid: 0, data_dir: FOLDER.into(), command, key: id, issuance_id: Some("a".into()), installation_epoch: None }, claimed: true, outcome: Some(json!({"status":"succeeded"})), issued_at: now, claimed_at: now });
        }
        let claims: BTreeMap<String,u64> = (0..MAX_CHECKPOINT_CLAIMS).map(|i| (format!("{:x}", Sha256::digest(i.to_le_bytes())), now)).collect();
        let n = claims.len();
        journal.checkpoint = Some(sign(&key, &json!({"domain":DOMAIN,"kind":"checkpoint","generation":1,"claims":claims,"folded":n,"resolved":n,"orphaned":0,"expired":0})).unwrap());
        journal.validate(key.public_key().as_ref()).unwrap();
        journal.committed();
        println!("BENCH journal {:.1} MB", serde_json::to_vec(&journal).unwrap().len() as f64 / 1e6);
        let submission = sign(&key, &json!({"domain":DOMAIN,"kind":"submission","receipt":fresh})).unwrap();
        for (name, request, ui) in [
            ("read settings", json!({"op":"read","name":"devices.json","nonce":NONCE}), false),
            ("send or change something", json!({"op":"issue","command":post("new")}), true),
            ("start what was sent", json!({"op":"claim","submission":submission,"nonce":NONCE}), false),
            ("record that it finished", json!({"op":"finish","key":kept.key,"nonce":NONCE,"outcome":{"status":"succeeded"}}), false),
            ("save settings", json!({"op":"write","name":"devices.json","expectedRevision":0,"value":{"version":1},"nonce":NONCE}), false),
        ] {
            println!("BENCH {name}: {}", broker::transaction(&journal, &key, FOLDER, &request, ui, !ui).map(|_| "ok".to_string()).unwrap_or_else(|e| e));
        }
        // The Mac and Linux broker's steps around a write.
        for i in 0..4 {
            let start = std::time::Instant::now();
            let backup = journal.compaction_would_fold(COMPACT_AT).then(|| journal.clone());
            let refused = journal.compact_if_due(&key, COMPACT_AT).is_err();
            if let (true, Some(backup)) = (refused, backup) { journal = backup; }
            journal.committed();
            println!("BENCH write {i}: {:.1} ms CPU, {}", start.elapsed().as_secs_f64()*1e3, if refused {"refused"} else {"accepted"});
        }
        let shared = std::env::var("SHARED").unwrap();
        let (file, public) = (format!("{shared}/new.json"), format!("{shared}/new.key"));
        if std::env::var("MODE").unwrap() == "new" {
            std::fs::write(file, serde_json::to_vec(&journal).unwrap()).unwrap();
            std::fs::write(public, key.public_key().as_ref()).unwrap();
        } else {
            let answer = Journal::open(&std::fs::read(file).unwrap(), &std::fs::read(public).unwrap());
            println!("BENCH older version opens the new file: {}", answer.map(|_| "ok".to_string()).unwrap_or_else(|e| e));
        }
    }
}
