//! A prompt exists only for the lifetime of a direct service connection.
//! The app can read it and return one exact intent. It cannot create a
//! prompt, select its pins, supply a timestamp, or obtain an agreement.
use super::*;
use roster::enrollment::{Action, Prompt};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const STEADY: Duration = Duration::from_millis(500);
const CHANGED: &str = "Alfred confirmation is no longer current";
type Id = [u8; 16];
// Windows uses UID zero for every SID, with a distinct authority per SID.
type Owner = (Key, u32, String);
type Slots = Arc<Mutex<BTreeMap<Owner, Slot>>>;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

struct Slot {
    token: Id,
    attempt: Attempt,
    service: Key,
    issued: u64,
    roster: (String, u64),
    deadline: Instant,
    first_read: Option<Instant>,
    prompt: Prompt,
    view: Value,
    send: Box<dyn FnOnce(Action) -> Result<(), String> + Send>,
}

impl Slot {
    fn current(&self, membership: &Membership<'_>, now: u64) -> bool {
        Instant::now() < self.deadline
            && self.attempt.live(now)
            && now
                .checked_sub(self.issued)
                .is_some_and(|age| age < CHECK_MS)
            && membership
                .journal
                .documents
                .get(&self.roster.0)
                .is_some_and(|doc| doc.revision == self.roster.1)
            && matches!(&membership.record, Record::Pending { attempt } if attempt == &self.attempt)
            && membership.installation.as_ref().is_some_and(|local| {
                local.entry.retired.is_none() && local.entry.identity.service == self.service
            })
    }
}

/// One per broker process. It contains no keys, journal copy or network
/// connection. A service restart discards all pending user gestures.
#[derive(Default)]
pub struct Desktop {
    slots: Slots,
}

/// Owned by the driver while it waits. Dropping an old or cancelled future
/// cannot dismiss a newer question, even within the same attempt.
#[must_use]
pub struct Presentation {
    slots: Slots,
    owner: Owner,
    token: Id,
}

impl Drop for Presentation {
    fn drop(&mut self) {
        if let Ok(mut slots) = self.slots.lock() {
            if slots
                .get(&self.owner)
                .is_some_and(|s| s.token == self.token)
            {
                slots.remove(&self.owner);
            }
        }
    }
}

impl Desktop {
    // Called only by the enrollment controller, under the journal lock.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::alfred_membership) fn present(
        &self,
        authority: Key,
        local: roster::enrollment::Installation<'_>,
        attempt: &Attempt,
        issued: u64,
        roster: (String, u64),
        prompt: Prompt,
        send: impl FnOnce(Action) -> Result<(), String> + Send + 'static,
    ) -> Result<Presentation, String> {
        let roster::Site::Computer(device) = local.site else {
            return Err("Expected an installed computer".into());
        };
        if !matches!(prompt, Prompt::ShowNumber { .. } | Prompt::Confirm { .. })
            || prompt.attempt_id() != attempt.id
        {
            return Err(CHANGED.into());
        }
        let remaining = crate::now_ms()
            .checked_sub(issued)
            .and_then(|age| CHECK_MS.checked_sub(age))
            .filter(|ms| *ms > 0)
            .ok_or(CHANGED)?;
        let owner = (authority, local.uid, local.folder.to_owned());
        let mut token = [0; 16];
        SystemRandom::new()
            .fill(&mut token)
            .map_err(|_| "Cannot prepare Alfred prompt")?;
        let mut view = serde_json::to_value(&prompt).map_err(|e| e.to_string())?;
        view["token"] = json!(hex(&token));
        view["phone"] = json!(hex(&local.roots.phone));
        let slot = Slot {
            token,
            attempt: attempt.clone(),
            service: device.service,
            issued,
            roster,
            deadline: Instant::now() + Duration::from_millis(remaining),
            first_read: None,
            prompt,
            view,
            send: Box::new(send),
        };
        self.slots
            .lock()
            .map_err(|_| CHANGED)?
            .insert(owner.clone(), slot);
        Ok(Presentation {
            slots: self.slots.clone(),
            owner,
            token,
        })
    }

    pub(super) fn state(
        &self,
        journal: &mut Journal,
        authority: Key,
        scope: &Scope<'_>,
    ) -> Result<Value, String> {
        let m = journal.alfred_membership(scope.uid, scope.folder)?;
        let mut slots = self.slots.lock().map_err(|_| CHANGED)?;
        let now = crate::now_ms();
        // Turning off a pending check leaves a Cancelled record with no ID.
        // Its durable tombstone still permits an exact retry after a lost ack.
        let (phase, id) = match (&m.installation, &m.record) {
            (Some(local), _) if local.entry.retired.is_some() => {
                let pending = matches!(
                    m.record,
                    Record::Removed {
                        acknowledged: false,
                        ..
                    }
                );
                (
                    if pending { "removalPending" } else { "off" },
                    local.entry.retired,
                )
            }
            // Expiry ends the check without changing the journal on a read.
            // Off can still retire the original attempt while offline.
            (Some(_), Record::Pending { attempt }) => (
                if attempt.live(now) { "pending" } else { "off" },
                Some(attempt.id),
            ),
            (Some(_), Record::Matched { attempt, .. }) => ("matched", Some(attempt.id)),
            (_, Record::Cancelled { .. }) => ("off", None),
            _ => return Err("Inconsistent installed Alfred state".into()),
        };
        let owner = (authority, scope.uid, scope.folder.to_owned());
        let prompt = match slots.get_mut(&owner) {
            Some(slot) if slot.current(&m, now) => {
                slot.first_read.get_or_insert_with(Instant::now);
                slot.view.clone()
            }
            _ => {
                slots.remove(&owner);
                Value::Null
            }
        };
        Ok(json!({"phase":phase, "attemptId":id.map(|v|hex(&v)), "prompt":prompt}))
    }

    pub(super) fn answer(
        &self,
        journal: &mut Journal,
        authority: Key,
        scope: &Scope<'_>,
        prompt: &Value,
        intent: &str,
    ) -> Result<(), String> {
        let action = match intent {
            // Only the bundled Mac client currently has a system presence
            // check. Other platforms can decline or turn off locally.
            "yes" if cfg!(target_os = "macos") && !cfg!(feature = "apexdriver-preview") => {
                Action::Yes
            }
            "no" => Action::No,
            "later" => Action::Later,
            _ => return Err("Unsupported Alfred confirmation".into()),
        };
        let m = journal.alfred_membership(scope.uid, scope.folder)?;
        let owner = (authority, scope.uid, scope.folder.to_owned());
        let mut slots = self.slots.lock().map_err(|_| CHANGED)?;
        let slot = slots.get(&owner).ok_or(CHANGED)?;
        let read = slot.first_read.ok_or(CHANGED)?;
        if !slot.current(&m, crate::now_ms()) {
            slots.remove(&owner);
            return Err(CHANGED.into());
        }
        if prompt != &slot.view
            || !slot.prompt.allows(&action)
            || (action == Action::Yes && read.elapsed() < STEADY)
        {
            return Err(CHANGED.into());
        }
        let slot = slots.remove(&owner).ok_or(CHANGED)?;
        drop(slots);
        (slot.send)(action)
    }

    pub(super) fn dismiss(&self, authority: Key, scope: &Scope<'_>, id: Id) {
        // Off never depends on the volatile prompt or either private key.
        if let Ok(mut slots) = self.slots.lock() {
            let owner = (authority, scope.uid, scope.folder.to_owned());
            if slots.get(&owner).is_some_and(|slot| slot.attempt.id == id) {
                slots.remove(&owner);
            }
        }
    }
}
