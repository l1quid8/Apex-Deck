//! A note beside the journal: that there is one, which one was saved last, and
//! that this one has a log. It holds nothing secret and grants nothing.
//!
//! Without it, a journal or a log that went missing looked like one that never
//! was, and used submissions were forgotten without a word. Whoever can remove
//! the note as well is root already.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const FILE: &str = "journal-head";

#[derive(Default, Serialize, Deserialize)]
struct Head {
    generation: u64,
    /// SHA-256 of the journal.json that has a log beside it. Bound to the exact
    /// file, because a failed update puts an older one back, without a log if
    /// it had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logged: Option<String>,
}
fn digest(journal: &[u8]) -> String {
    format!("{:x}", Sha256::digest(journal))
}

/// The note to save. `logged` is the journal.json that has a log beside it, or
/// None on Windows, which has no log.
pub fn note(generation: u64, logged: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let logged = logged.map(digest);
    serde_json::to_vec(&Head { generation, logged }).map_err(|e| e.to_string())
}

/// Whether there is something at this path. Only the system's own "not found"
/// counts as no; `Path::exists` says no after a disk error too.
pub fn present(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("The protected files could not be read: {e}")),
    }
}

/// Refuse what was found at startup if part of it is missing. `journal` is the
/// generation and the bytes of journal.json, `log` says whether there is a log.
///
/// The answer can hold a line for the service's log: an older copy still loads,
/// because a failed update puts one back on purpose, and refusing it would lock
/// the person out of Deck.
pub fn check(
    note: Option<&[u8]>,
    journal: Option<(u64, &[u8])>,
    log: bool,
) -> Result<Option<String>, String> {
    let Some((generation, bytes)) = journal else {
        // The log is only ever written after a journal.json.
        return match note.is_some() || log {
            true => Err("The protected journal is missing; restore it from a backup. Refusing to forget used submissions.".into()),
            false => Ok(None),
        };
    };
    let Some(head) = note.map(|note| serde_json::from_slice::<Head>(note).unwrap_or_default())
    else {
        return Ok(None);
    };
    if !log && head.logged.is_some_and(|logged| logged == digest(bytes)) {
        return Err("The protected journal's log is missing; restore both from a backup. Refusing to forget used submissions.".into());
    }
    Ok((generation < head.generation).then(|| {
        format!("The protected journal is an older copy (generation {generation}, last saved {}). Submissions used since then are not on record.", head.generation)
    }))
}

/// Save a journal that is written whole, as on Windows, and see to it that the
/// note is there before the save counts. The note never comes before the first
/// journal: a crash in between would leave a note about nothing, which refuses
/// to start. Beside an older journal it comes first, so that a failure changes
/// nothing.
pub fn save(
    journal_exists: bool,
    noted: bool,
    write_journal: impl FnOnce() -> Result<(), String>,
    write_note: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if noted {
        return write_journal();
    }
    if journal_exists {
        write_note()?;
        return write_journal();
    }
    write_journal()?;
    write_note()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_missing_journal_is_refused_only_where_there_was_one() {
        assert_eq!(
            check(None, None, false).unwrap(),
            None,
            "a new installation"
        );
        let real = note(3, None).unwrap();
        for (note, log) in [
            (Some(&real[..]), false),
            (Some(&b"damaged"[..]), false),
            (None, true),
        ] {
            assert!(check(note, None, log)
                .unwrap_err()
                .contains("journal is missing"));
        }
    }

    #[test]
    fn a_missing_log_is_refused_only_beside_the_journal_that_had_one() {
        let saved = note(4, Some(b"the journal")).unwrap();
        assert_eq!(
            check(Some(&saved), Some((4, b"the journal")), true).unwrap(),
            None
        );
        assert!(check(Some(&saved), Some((4, b"the journal")), false)
            .unwrap_err()
            .contains("log is missing"));
        // From before the note, or Windows.
        assert_eq!(check(None, Some((4, b"the journal")), false).unwrap(), None);
        assert_eq!(
            check(
                Some(&note(4, None).unwrap()),
                Some((4, b"the journal")),
                false
            )
            .unwrap(),
            None
        );
        // A failed update put back a journal that never had a log.
        let older = check(Some(&saved), Some((3, b"older")), false)
            .unwrap()
            .unwrap();
        assert!(older.contains("generation 3, last saved 4"));
        assert_eq!(
            check(Some(&saved), Some((4, b"another")), false).unwrap(),
            None
        );
        // A damaged note never locks anyone out of a journal that is there.
        assert_eq!(
            check(Some(b"damaged"), Some((3, b"older")), false).unwrap(),
            None
        );
    }

    #[test]
    fn a_path_that_cannot_be_looked_up_is_not_a_missing_file() {
        let dir = std::env::temp_dir();
        assert!(!present(&dir.join("apex-provenance-nothing-here")).unwrap());
        assert!(present(&dir).unwrap());
        let unreadable = dir.join("journal\0.json");
        assert!(!unreadable.exists(), "what the check used before");
        assert!(present(&unreadable)
            .unwrap_err()
            .contains("could not be read"));
    }

    #[test]
    fn a_whole_save_counts_only_with_its_note() {
        // What was written, in order, and whether the save counted.
        let run = |exists, noted, journal_ok: bool, note_ok: bool| {
            let done = RefCell::new(Vec::new());
            let write = |name, ok: bool| {
                if ok {
                    done.borrow_mut().push(name);
                    return Ok(());
                }
                Err("disk full".to_string())
            };
            let saved = save(
                exists,
                noted,
                || write("journal", journal_ok),
                || write("note", note_ok),
            );
            (done.take(), saved.is_ok())
        };
        assert_eq!(
            run(false, false, true, true),
            (vec!["journal", "note"], true),
            "the first save"
        );
        assert_eq!(
            run(false, false, false, true),
            (vec![], false),
            "no note without a journal"
        );
        assert_eq!(run(false, false, true, false), (vec!["journal"], false));
        assert_eq!(
            run(true, false, true, true),
            (vec!["note", "journal"], true)
        );
        assert_eq!(
            run(true, false, true, false),
            (vec![], false),
            "nothing changed"
        );
        assert_eq!(run(true, true, true, false), (vec!["journal"], true));
    }
}
