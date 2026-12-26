//! A note beside the journal that one exists, and how far it had come when the
//! broker last started. It holds nothing secret and grants nothing.
//!
//! Without it, a journal that went missing looked like a new installation, and
//! every used submission was forgotten without a word. Whoever can remove the
//! note as well is root already.
use serde::{Deserialize, Serialize};

pub const FILE: &str = "journal-head";

#[derive(Default, Serialize, Deserialize)]
struct Head {
    generation: u64,
}

/// What to do with the journal found at startup.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// For the service's log. An older copy still loads: a failed update puts
    /// one back on purpose, and refusing it would lock the person out of Deck.
    pub notice: Option<String>,
    /// The note to save, if it is not the one on disk.
    pub save: Option<Vec<u8>>,
}

/// `journal` is the generation of the journal that was loaded, or None when
/// there is no journal.json. `log` says whether there is a log beside it.
pub fn check(note: Option<&[u8]>, journal: Option<u64>, log: bool) -> Result<Found, String> {
    let Some(generation) = journal else {
        // The log is only ever written after a journal.json.
        return match note.is_some() || log {
            true => Err("The protected journal is missing; restore it from a backup. Refusing to forget used submissions.".into()),
            false => Ok(Found::default()),
        };
    };
    let known = note.map(|bytes| {
        serde_json::from_slice::<Head>(bytes)
            .unwrap_or_default()
            .generation
    });
    let notice = known.filter(|known| generation < *known).map(|known| {
        format!("The protected journal is an older copy (generation {generation}, last seen {known}). Submissions used since then are not on record.")
    });
    let save = match known == Some(generation) {
        true => None,
        false => Some(serde_json::to_vec(&Head { generation }).map_err(|e| e.to_string())?),
    };
    Ok(Found { notice, save })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_journal_is_refused_only_where_there_was_one() {
        assert_eq!(
            check(None, None, false).unwrap(),
            Found::default(),
            "a new installation"
        );
        for (note, log) in [
            (Some(&b"{\"generation\":3}"[..]), false),
            (Some(&b"damaged"[..]), false),
            (None, true),
        ] {
            assert!(check(note, None, log).unwrap_err().contains("missing"));
        }
    }

    #[test]
    fn the_note_follows_the_journal_and_an_older_copy_is_reported() {
        // An installation from before the note gets one, without a report.
        let first = check(None, Some(4), true).unwrap();
        assert_eq!(first.notice, None);
        let note = first.save.unwrap();
        assert_eq!(
            check(Some(&note), Some(4), false).unwrap(),
            Found::default()
        );
        let newer = check(Some(&note), Some(6), false).unwrap();
        assert!(newer.notice.is_none() && newer.save.is_some());
        let older = check(Some(&note), Some(3), false).unwrap();
        assert!(older.notice.unwrap().contains("generation 3, last seen 4"));
        // Reported once, then the copy in use counts.
        assert_eq!(
            check(older.save.as_deref(), Some(3), false).unwrap(),
            Found::default()
        );
        assert!(check(Some(b"damaged"), Some(3), false)
            .unwrap()
            .save
            .is_some());
    }
}
