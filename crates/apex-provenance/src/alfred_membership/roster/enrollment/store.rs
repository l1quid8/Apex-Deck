//! Serialized transaction boundary for the native enrollment roster.
//!
//! The callback owns durable I/O: it must serialize access to the journal,
//! persist the supplied change with the durability guarantees of its backing
//! store, and return `Ok` only once that change is durable. An error can be
//! ambiguous (the bytes may already have reached disk), so this adapter will
//! refuse further transactions until its caller reopens it from durable state.

use super::{Replica, Roots, Site};
use crate::{Change, Journal};

/// Owns a journal and serializes edits with their durable save.
///
/// `F` must persist the complete logical change represented by `Journal::change`
/// before returning success. Callers should construct a new `Store` after any
/// save error, using a journal reopened from durable storage.
pub struct Store<F> {
    journal: Journal,
    save: F,
    poisoned: bool,
}

impl<F> Store<F>
where
    F: FnMut(&mut Journal) -> Result<(), String>,
{
    /// Creates a store only from a journal with no uncommitted changes.
    pub fn new(journal: Journal, save: F) -> Result<Self, String> {
        if !matches!(journal.change()?, Change::None) {
            return Err("Enrollment journal has uncommitted changes".into());
        }
        Ok(Self {
            journal,
            save,
            poisoned: false,
        })
    }

    /// Run a membership check under the same lock as enrollment. A refusal
    /// can retire a renewal or record a conflict, so save even on refusal.
    /// Only opening the replica or failing to persist rolls back the edit.
    pub fn with_replica<T>(
        &mut self,
        uid: u32,
        folder: &str,
        roots: Roots,
        site: Site,
        check: impl FnOnce(&mut Replica<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.transaction(|journal| {
            let mut replica = journal.alfred_replica(uid, folder, roots, site)?;
            Ok(check(&mut replica))
        })?
    }

    /// Applies one in-memory edit and publishes its result only after saving.
    ///
    /// The journal's rollback record is used on validation errors, so this
    /// path does not clone the full journal. A failed save poisons the store:
    /// persistence may have succeeded before the callback reported an error.
    pub(in crate::alfred_membership) fn transaction<T>(
        &mut self,
        edit: impl FnOnce(&mut Journal) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.poisoned {
            return Err(
                "Enrollment journal state is uncertain; reopen it from durable storage".into(),
            );
        }

        let result = match edit(&mut self.journal) {
            Ok(result) => result,
            Err(error) => {
                if self.journal.rollback().is_err() {
                    self.poisoned = true;
                }
                return Err(error);
            }
        };

        let change = match self.journal.change() {
            Ok(change) => change,
            Err(error) => {
                if self.journal.rollback().is_err() {
                    self.poisoned = true;
                }
                return Err(error);
            }
        };
        if matches!(change, Change::None) {
            return Ok(result);
        }

        if let Err(error) = (self.save)(&mut self.journal) {
            self.poisoned = true;
            // Best effort only: if a rewrite was staged, rollback cannot
            // restore it. Poisoning prevents this in-memory state being reused.
            let _ = self.journal.rollback();
            return Err(error);
        }

        self.journal.committed();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::{cell::RefCell, rc::Rc};

    fn read(journal: &Journal, name: &str) -> Value {
        journal
            .read_document(7, "/synthetic", name, true)
            .unwrap()
            .value
    }

    #[test]
    fn denied_read_retires_expired_renewal_even_across_restart() {
        use crate::alfred_membership::roster::{signing_identity, Renewal};
        let key = crate::new_key().unwrap();
        let roots = Roots {
            alfred: [1; 16],
            home: [2; 32],
            phone: signing_identity(&key),
            phone_endpoint: [3; 32],
        };
        let mut phone = Journal::new();
        let mut signer = phone
            .alfred_replica(7, "/phone", roots, Site::Phone)
            .unwrap();
        assert!(signer.read_home().is_err());
        let issued = 10;
        let renewal = Renewal {
            issued,
            signatures: vec![signer.attest(issued, &key, issued).unwrap()],
        };
        let mut disk = Vec::new();
        {
            let mut store = Store::new(Journal::new(), |journal| {
                disk = serde_json::to_vec(journal).unwrap();
                Ok(())
            })
            .unwrap();
            store
                .with_replica(7, "/home", roots, Site::Home, |home| {
                    assert_eq!(home.read_home()?, (roots.alfred, roots.home));
                    home.renew(renewal, issued)
                })
                .unwrap();
            assert!(store
                .with_replica(7, "/home", roots, Site::Home, |home| {
                    home.current_until(issued + 86_400_000)?
                        .ok_or("stale".into())
                })
                .is_err());
        }
        let mut reopened = Journal::open(&disk, &[]).unwrap();
        let mut home = reopened
            .alfred_replica(7, "/home", roots, Site::Home)
            .unwrap();
        assert_eq!(home.current_until(issued + 1).unwrap(), None);
    }

    #[test]
    fn saves_both_document_edits_as_one_delta_before_returning() {
        let observed = Rc::new(RefCell::new(Vec::new()));
        let captured = observed.clone();
        let mut store = Store::new(Journal::new(), move |journal| {
            match journal.change()? {
                Change::Append(line) => captured.borrow_mut().push(line),
                Change::None => panic!("expected a document delta"),
                Change::Rewrite => panic!("unexpected rewrite"),
            }
            Ok(())
        })
        .unwrap();

        let result = store
            .transaction(|journal| {
                let first = journal.write_document(
                    7,
                    "/synthetic",
                    "devices.json",
                    0,
                    json!({"members": ["phone"]}),
                    true,
                )?;
                let second = journal.write_document(
                    7,
                    "/synthetic",
                    "computer-enabled.json",
                    0,
                    json!({"enabled": true}),
                    true,
                )?;
                Ok((first.revision, second.revision))
            })
            .unwrap();

        assert_eq!(result, (1, 1));
        let lines = observed.borrow();
        assert_eq!(lines.len(), 1);
        let delta: Value = serde_json::from_slice(&lines[0]).unwrap();
        assert_eq!(delta["d"].as_object().unwrap().len(), 2);
    }

    #[test]
    fn edit_error_rolls_back_without_saving_or_poisoning() {
        let saves = Rc::new(RefCell::new(0));
        let counter = saves.clone();
        let mut store = Store::new(Journal::new(), move |_| {
            *counter.borrow_mut() += 1;
            Ok(())
        })
        .unwrap();

        let error = store
            .transaction(|journal| {
                journal.write_document(
                    7,
                    "/synthetic",
                    "devices.json",
                    0,
                    json!({"members": []}),
                    true,
                )?;
                Err::<(), _>("synthetic validation failure".into())
            })
            .unwrap_err();
        assert_eq!(error, "synthetic validation failure");
        assert_eq!(*saves.borrow(), 0);
        assert_eq!(read(&store.journal, "devices.json"), Value::Null);
    }

    #[test]
    fn failed_torn_save_requires_reopen_and_restart_skips_partial_line() {
        let base = serde_json::to_vec(&Journal::new()).unwrap();
        let log = Rc::new(RefCell::new(Vec::new()));
        let failed_log = log.clone();
        let mut store = Store::new(Journal::new(), move |journal| {
            if let Change::Append(mut line) = journal.change()? {
                line.pop(); // Simulate a torn, unacknowledged append.
                failed_log.borrow_mut().extend(line);
            }
            Err("synthetic interrupted save".into())
        })
        .unwrap();

        assert_eq!(
            store
                .transaction(|journal| {
                    journal.write_document(
                        7,
                        "/synthetic",
                        "devices.json",
                        0,
                        json!({"members": ["phone"]}),
                        true,
                    )
                })
                .unwrap_err(),
            "synthetic interrupted save"
        );
        assert!(store
            .transaction(|_| Ok(()))
            .unwrap_err()
            .contains("uncertain"));

        let reopened = Journal::open_with_log(&base, &log.borrow(), &[]).unwrap();
        assert_eq!(read(&reopened, "devices.json"), Value::Null);
    }

    #[test]
    fn uncertain_error_after_persistence_requires_reopen_to_observe_commit() {
        let durable = Rc::new(RefCell::new(Vec::new()));
        let persisted = durable.clone();
        let mut store = Store::new(Journal::new(), move |journal| {
            *persisted.borrow_mut() = serde_json::to_vec(journal).unwrap();
            Err("synthetic acknowledgement lost after persistence".into())
        })
        .unwrap();

        assert!(store
            .transaction(|journal| {
                journal.write_document(
                    7,
                    "/synthetic",
                    "devices.json",
                    0,
                    json!({"members": ["phone"]}),
                    true,
                )
            })
            .is_err());
        assert!(store.transaction(|_| Ok(())).is_err());

        let reopened = Journal::open(&durable.borrow(), &[]).unwrap();
        assert_eq!(
            read(&reopened, "devices.json"),
            json!({"members": ["phone"]})
        );
    }
}
