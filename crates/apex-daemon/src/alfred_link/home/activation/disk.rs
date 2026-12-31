//! A single-purpose, owner-only home journal outside ordinary app backups.
//! The signature binds each snapshot to the installation. Freshness still
//! requires a new, unanimous renewal on each boot.
use super::*;
use crate::{
    alfred_link::home::{check, server_signature},
    files,
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
};

const LIMIT: usize = 16 * 1024 * 1024;
const FILE: &str = "membership-v1.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    journal: String,
    proof: Signed,
}

fn document(scope: Key, journal: &str) -> Value {
    json!({"domain":DOMAIN, "kind":"alfred.home.journal.v1",
           "scope":scope, "digest":Sha256::digest(journal.as_bytes()).as_slice()})
}

fn encode(home: &Installation, journal: &Journal) -> Result<String, String> {
    journal.require_home_journal(home.pins.uid, &home.pins.data_dir)?;
    let journal = serde_json::to_string(journal).map_err(|_| INVALID)?;
    let proof = server_signature(home.endpoint.secret_key(), &document(home.scope, &journal))?;
    let record = serde_json::to_string(&Record { journal, proof }).map_err(|_| INVALID)?;
    if record.len() > LIMIT {
        return Err("Alfred membership journal is full".into());
    }
    Ok(record)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64, u64);

fn stamp(meta: std::fs::Metadata, uid: u32) -> Result<Stamp, String> {
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != uid
        || meta.mode() & 0o7777 != 0o600
        || meta.len() > LIMIT as u64
    {
        return Err(INVALID.into());
    }
    Ok(Stamp(
        meta.dev(),
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.len(),
    ))
}

pub(super) struct Snapshot {
    file: PathBuf,
    uid: u32,
    expected: Cell<Option<Stamp>>,
}

impl Snapshot {
    pub(super) fn create(
        home: &Installation,
        journal: Journal,
        initialize: impl FnOnce(Journal) -> Result<(), String>,
    ) -> Result<(), String> {
        let bytes = encode(home, &journal)?;
        let dir = &home.location.state;
        let path = dir.join(FILE);
        let uid = home.pins.uid;
        // Reserve the name durably, but leave nothing a restart could
        // accept until the new queue's creation has been confirmed.
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|_| INVALID)?;
        file.sync_all()
            .and_then(|_| File::open(dir)?.sync_all())
            .map_err(|_| INVALID)?;
        let reserved = stamp(file.metadata().map_err(|_| INVALID)?, uid)?;
        initialize(journal)?;
        if stamp(path.symlink_metadata().map_err(|_| INVALID)?, uid)? != reserved {
            return Err(INVALID.into());
        }
        // Commit through the original descriptor. Never replace a different
        // file or clear an uncertain reservation for another first attempt.
        file.write_all(bytes.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| INVALID)?;
        let (saved, actual) = Self::read(&path, uid)?;
        if saved != bytes.as_bytes() || actual != stamp(file.metadata().map_err(|_| INVALID)?, uid)?
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn read(file: &Path, uid: u32) -> Result<(Vec<u8>, Stamp), String> {
        let input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(file)
            .map_err(|_| INVALID)?;
        let expected = stamp(input.metadata().map_err(|_| INVALID)?, uid)?;
        let mut bytes = Vec::new();
        input
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| INVALID)?;
        if bytes.len() > LIMIT
            || stamp(file.symlink_metadata().map_err(|_| INVALID)?, uid)? != expected
        {
            return Err(INVALID.into());
        }
        Ok((bytes, expected))
    }

    pub(super) fn open(home: &Installation) -> Result<(Self, Journal), String> {
        let file = home.location.state.join(FILE);
        let uid = home.pins.uid;
        let (bytes, expected) = Self::read(&file, uid)?;
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        let pins = &home.pins;
        check(
            &pins.home,
            &record.proof,
            document(home.scope, &record.journal),
        )?;
        let mut journal = Journal::open(record.journal.as_bytes(), &pins.home)?;
        journal.require_home_journal(uid, &pins.data_dir)?;
        let r = journal.alfred_replica(uid, &pins.data_dir, pins.roots(), Site::Home)?;
        if r.head_at(pins.anchor.revision) != Some(pins.anchor) {
            return Err(INVALID.into());
        }
        let snapshot = Self {
            file,
            uid,
            expected: Cell::new(Some(expected)),
        };
        snapshot.check()?;
        Ok((snapshot, journal))
    }

    fn current(&self) -> Result<Stamp, String> {
        stamp(self.file.symlink_metadata().map_err(|_| INVALID)?, self.uid)
    }

    pub(super) fn check(&self) -> Result<(), String> {
        if self.expected.get() != Some(self.current()?) {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(super) fn save(&self, home: &Installation, journal: &Journal) -> Result<(), String> {
        self.check()?;
        self.expected.set(None);
        let encoded = encode(home, journal)?;
        files::write_private(&self.file, &encoded)?;
        // Never adopt a replacement file just because it has the right mode.
        let (saved, next) = Self::read(&self.file, self.uid)?;
        if saved != encoded.as_bytes() {
            return Err(INVALID.into());
        }
        self.expected.set(Some(next));
        Ok(())
    }
}
