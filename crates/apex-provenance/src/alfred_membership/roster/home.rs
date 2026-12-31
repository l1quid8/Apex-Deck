//! Home-only evidence outside the ordinary assistant backup. Keep just
//! message digests and positions in signed memory seals, never the words.
use super::*;

const MAX_SENDS: usize = 4096;
const MAX_SEALS: usize = 256;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Protection {
    sent: BTreeSet<(Key, Key)>,
    withdrawals: Vec<(Key, BTreeSet<u32>)>,
}

impl Protection {
    pub(super) fn empty(&self) -> bool {
        self.sent.is_empty() && self.withdrawals.is_empty()
    }

    pub(super) fn validate(&self, site: Site) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        if (site != Site::Home && !self.empty())
            || self.sent.len() > MAX_SENDS
            || self.sent.iter().any(|(_, message)| *message == [0; 32])
            || self.withdrawals.len() > MAX_SEALS
            || self
                .withdrawals
                .iter()
                .any(|(seal, rows)| *seal == [0; 32] || !seen.insert(*seal) || rows.is_empty())
        {
            return Err("Invalid Alfred home recovery state".into());
        }
        Ok(())
    }
}

impl Journal {
    /// A private home snapshot must never export a broker's other ledgers,
    /// submissions, receipts or archives, even to the same account.
    pub fn require_home_journal(&self, uid: u32, folder: &str) -> Result<(), String> {
        if self.documents.len() != 1
            || !self
                .documents
                .contains_key(&document_key(uid, folder, ROSTER)?)
            || !self.entries.is_empty()
            || self.checkpoint.is_some()
            || !self.archive.is_empty()
        {
            return Err("Expected a dedicated Alfred home journal".into());
        }
        Ok(())
    }
}

impl Replica<'_> {
    /// Transport filter for signed suspensions only. A computer can turn
    /// sharing off without a live renewal and retry until the phone commits
    /// its removal. These endpoints grant no read, work or renewal rights.
    pub fn suspension_peers(&self) -> BTreeSet<Key> {
        let view = self.view();
        if self.site != Site::Home || view.stopped || self.state.conflict.is_some() {
            return BTreeSet::new();
        }
        view.members.values().map(|m| m.device.endpoint).collect()
    }

    /// Call under Store::with_replica before advertising even the list
    /// protocol. The old renewal stays retired across a backwards clock.
    pub fn begin_home_recovery(&mut self, now: u64) -> Result<(), String> {
        self.read_home()?;
        let mut state = self.state.clone();
        let backwards = now == 0 || now < state.observed_ms;
        let issued = state.renewal.take().map_or(0, |grant| grant.issued);
        let after = now
            .max(issued)
            .checked_add(1)
            .ok_or("Alfred clock exhausted")?;
        state.clock_floor = state.clock_floor.max(after);
        state.observed_ms = state.observed_ms.max(now);
        self.save(state)?;
        if backwards {
            return Err("Alfred home clock moved backwards".into());
        }
        Ok(())
    }

    /// The caller must wait for the transaction to commit before release.
    /// An uncertain delivery consumes its reservation permanently.
    pub fn reserve_reply(&mut self, assistant: &str, message: Key, now: u64) -> Result<(), String> {
        self.read_home()?;
        if message == [0; 32] || self.current_until(now)?.is_none() {
            return Err("Invalid Alfred reply reservation".into());
        }
        let mut state = self.state.clone();
        let scope = digest(&(DOMAIN, "alfred.home.assistant.v1", assistant))?;
        if state.protection.sent.len() >= MAX_SENDS
            || !state.protection.sent.insert((scope, message))
        {
            return Err("Alfred cannot confirm a new provider dispatch".into());
        }
        self.save(state)
    }

    /// Settlement and accounting share the assistant transaction. If that
    /// transaction is missing after a restore, don't spend on later messages.
    pub fn require_settled_replies(
        &self,
        assistant: &str,
        terminal: &BTreeSet<Key>,
    ) -> Result<(), String> {
        self.read_home()?;
        let scope = digest(&(DOMAIN, "alfred.home.assistant.v1", assistant))?;
        if self
            .state
            .protection
            .sent
            .iter()
            .any(|(id, key)| *id == scope && !terminal.contains(key))
        {
            return Err("Restored Alfred is missing a previous reply settlement".into());
        }
        Ok(())
    }

    /// Only validated positions from a committed copy may reach here.
    pub fn protect_withdrawal(&mut self, seal: Key, rows: &BTreeSet<u32>) -> Result<(), String> {
        self.read_home()?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut state = self.state.clone();
        let saved = &mut state.protection.withdrawals;
        if let Some((_, prior)) = saved.iter_mut().find(|(key, _)| *key == seal) {
            if rows.is_subset(prior) {
                return Ok(());
            }
            prior.extend(rows);
        } else {
            saved.push((seal, rows.clone()));
        }
        state.protection.validate(self.site)?;
        self.save(state)
    }

    pub fn require_withdrawals(
        &self,
        seal: Key,
        saved: Option<&BTreeSet<u32>>,
    ) -> Result<(), String> {
        self.read_home()?;
        if let Some((_, prior)) = self
            .state
            .protection
            .withdrawals
            .iter()
            .find(|(key, _)| *key == seal)
        {
            if !saved.is_some_and(|current| prior.is_subset(current)) {
                return Err("Restored Alfred history is missing memory withdrawals".into());
            }
        }
        Ok(())
    }

    /// The saved sets only grow. A page opened before any addition expires.
    pub fn withdrawn_count(&self) -> usize {
        self.state
            .protection
            .withdrawals
            .iter()
            .map(|(_, rows)| rows.len())
            .sum()
    }
}
