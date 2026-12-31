//! Local read progress only. No transcript or memory, no remote cursor,
//! and no authority to read. The private journal commits after display.
use super::*;

const MAX_ASSISTANTS: usize = 32;
const MAX_EXCHANGES: usize = 64;
const INVALID: &str = "Invalid Alfred reader checkpoint";

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Book {
    owner: Option<Key>,
    // Both keys and IDs are lowercase SHA-256 hex. Use a vector on disk
    // so duplicate or unsorted message IDs cannot be silently normalized.
    entries: BTreeMap<String, Vec<String>>,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

impl Membership<'_> {
    /// Direct installed Off must work even without pins, network access or
    /// a readable roster. Replace a corrupt checkpoint without decoding it.
    pub(in crate::alfred_membership) fn clear_checkpoints(&mut self) -> Result<(), String> {
        let Some(doc) = self.journal.documents.get(&self.checkpoints) else {
            return Ok(());
        };
        let empty = serde_json::to_value(Book::default()).map_err(|_| INVALID)?;
        if doc.value != empty {
            self.journal
                .store_document(self.checkpoints.clone(), doc.revision, empty)?;
        }
        Ok(())
    }
}

/// Captured before the home sends a snapshot. A second stream may win the
/// race to present it. The losing stream cannot rewind the durable record.
pub struct Checkpoint {
    owner: Key,
    assistant: String,
    revision: u64,
    book: Book,
}

impl Replica<'_> {
    fn checkpoint_owner(&mut self, at: u64) -> Result<Key, String> {
        if self.site == Site::Home || self.current_until(at)?.is_none() {
            return Err("Alfred reader is not current".into());
        }
        digest(&(
            DOMAIN,
            "alfred.reader.v1",
            self.state.owner,
            self.site,
            self.target(self.identity()),
        ))
    }

    pub fn checkpoint(&mut self, assistant: Key, at: u64) -> Result<Checkpoint, String> {
        let owner = self.checkpoint_owner(at)?;
        let assistant = assistant
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let (revision, book) = match self.local.journal.documents.get(&self.local.checkpoints) {
            None => (0, Book::default()),
            Some(doc) => (
                doc.revision,
                serde_json::from_value::<Book>(doc.value.clone()).map_err(|_| INVALID)?,
            ),
        };
        if book.owner.is_some_and(|key| key != owner)
            || (book.owner.is_none() && !book.entries.is_empty())
            || book.entries.len() > MAX_ASSISTANTS
            || book.entries.iter().any(|(id, rows)| {
                !valid_digest(id)
                    || rows.is_empty()
                    || rows.len() > MAX_EXCHANGES
                    || rows.iter().any(|r| !valid_digest(r))
                    || rows.windows(2).any(|w| w[0] >= w[1])
            })
        {
            return Err(INVALID.into());
        }
        Ok(Checkpoint {
            owner,
            assistant,
            revision,
            book,
        })
    }
}

impl Checkpoint {
    pub fn contains(&self, id: &str) -> bool {
        self.book
            .entries
            .get(&self.assistant)
            .is_some_and(|rows| rows.binary_search_by(|s| s.as_str().cmp(id)).is_ok())
    }

    /// The caller holds the membership transaction. The sink must upsert by
    /// message ID, since display can succeed immediately before a lost save.
    /// Revalidate the live read proof on both sides of that synchronous call.
    pub fn present(
        mut self,
        roster: &mut Replica<'_>,
        ids: BTreeSet<String>,
        mut current: impl FnMut(&mut Replica<'_>) -> Result<u64, String>,
        display: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let key = &roster.local.checkpoints;
        let revision = roster
            .local
            .journal
            .documents
            .get(key)
            .map_or(0, |d| d.revision);
        if revision != self.revision {
            return Err("A newer Alfred reader checkpoint was saved".into());
        }
        if ids.len() > MAX_EXCHANGES || ids.iter().any(|id| !valid_digest(id)) {
            return Err(INVALID.into());
        }
        let changed = self
            .book
            .entries
            .get(&self.assistant)
            .map_or(!ids.is_empty(), |old| !old.iter().eq(ids.iter()));
        let next = if changed {
            if ids.is_empty() {
                self.book.entries.remove(&self.assistant);
            } else {
                self.book
                    .entries
                    .insert(self.assistant, ids.into_iter().collect());
            }
            if self.book.entries.len() > MAX_ASSISTANTS {
                return Err("Alfred reader checkpoint capacity reached".into());
            }
            self.book.owner = Some(self.owner);
            Some(serde_json::to_value(self.book).map_err(|_| INVALID)?)
        } else {
            None
        };
        let mut check = |r: &mut Replica<'_>| {
            let at = current(r)?;
            if r.checkpoint_owner(at)? != self.owner {
                return Err("Changed Alfred reader".to_string());
            }
            Ok(())
        };
        check(roster)?;
        display()?;
        check(roster)?;
        if let Some(value) = next {
            roster.local.journal.store_document(
                roster.local.checkpoints.clone(),
                revision,
                value,
            )?;
        }
        Ok(())
    }
}
