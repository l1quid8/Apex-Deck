//! A sealed source must not keep a second set of forgotten words. It stores
//! references, hydrates only from current facts and checks the original seal.
//! After an uncertain send the home can acknowledge a seal without the source
//! sending the words again. Withdrawals only grow for a given seal.
use super::*;

pub(super) const WITHDRAWALS: &str = "alfredWithdrawalsV1";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reconcile {
    pub(super) seal: Key,
    pub(super) withdrawn: BTreeSet<u32>,
}

pub(super) fn withdrawals(a: &PersonalAssistant) -> Result<Vec<Reconcile>, String> {
    a.extra
        .get(WITHDRAWALS)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map(|v| v.unwrap_or_default())
        .map_err(|_| "Unreadable Alfred memory withdrawals".into())
}

pub(super) fn check_withdrawals(
    roster: &apex_provenance::alfred_membership::roster::Replica<'_>,
    manifest: &Manifest,
    saved: &[Reconcile],
) -> Result<(), String> {
    let rows = saved
        .iter()
        .find(|w| w.seal == manifest.digest)
        .map(|w| &w.withdrawn);
    roster.require_withdrawals(manifest.digest, rows)
}

impl Snapshot {
    pub(super) fn references(&self) -> Self {
        let mut stored = self.clone();
        for row in &mut stored.rows {
            if let History::Memory { text, .. } = row {
                text.clear();
            }
        }
        stored
    }

    // A correction supersedes the old ID. New facts and unrelated messages
    // must not invalidate a retry of the original revision.
    fn visit_memories(&mut self, a: &PersonalAssistant, now: u64) -> Result<Reconcile, String> {
        let mut check = Reconcile {
            seal: self.manifest.digest,
            withdrawn: BTreeSet::new(),
        };
        let origin = self
            .manifest
            .route
            .source
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect::<String>();
        let prefix = format!("{origin}/memory/");
        let facts: BTreeMap<_, _> = a.facts.iter().map(|f| (f.id.as_str(), f)).collect();
        if now == 0 || facts.len() != a.facts.len() {
            return Err("Cannot verify Alfred memory".into());
        }
        for (position, row) in self.rows.iter_mut().enumerate() {
            let History::Memory {
                id,
                at,
                expires,
                text,
            } = row
            else {
                continue;
            };
            let id = id
                .strip_prefix(&prefix)
                .ok_or("Wrong Alfred memory origin")?;
            if let Some(fact) = facts.get(id).filter(|f| {
                f.current(now)
                    && f.created_at == *at
                    && f.expires_at == *expires
                    && (text.is_empty() || f.text == *text)
            }) {
                text.clone_from(&fact.text);
            } else {
                check.withdrawn.insert(
                    position
                        .try_into()
                        .map_err(|_| "Invalid Alfred memory index")?,
                );
            }
        }
        Ok(check)
    }

    pub(super) fn require_current(&mut self, a: &PersonalAssistant, at: u64) -> Result<(), String> {
        if !self.visit_memories(a, at)?.withdrawn.is_empty()
            || fingerprint(&self.manifest, &self.rows)? != self.manifest.digest
        {
            return Err("Alfred memory changed. Check the last transfer receipt.".into());
        }
        Ok(())
    }
}

impl Archive {
    pub(super) fn staged(&self, expected: &Manifest) -> Result<Snapshot, String> {
        self.copies
            .iter()
            .find(|s| s.manifest == *expected && s.rows.len() == expected.count)
            .cloned()
            .ok_or_else(|| "Missing staged Alfred history".into())
    }
}

impl Reconcile {
    pub(super) fn current(
        source: &Host,
        a: &PersonalAssistant,
        m: &Manifest,
    ) -> Result<Self, String> {
        let mut check = Archive::open(source)?.staged(m)?.visit_memories(a, now())?;
        if let Some(
            State::Restricted {
                manifest,
                withdrawn,
            }
            | State::Joined {
                manifest,
                withdrawn,
                ..
            },
        ) = state(a)?
        {
            if manifest != *m {
                return Err("Changed Alfred history".into());
            }
            check.withdrawn.extend(withdrawn);
        }
        Ok(check)
    }

    // Compare with the last signed acknowledgement. The acknowledgement
    // suppresses duplicate checks only, never a new withdrawal.
    pub(super) fn pending(
        source: &Host,
        a: &PersonalAssistant,
        m: &Manifest,
        acknowledged: &BTreeSet<u32>,
    ) -> Result<(bool, Option<u64>), String> {
        let mut copy = Archive::open(source)?.staged(m)?;
        let current = copy.visit_memories(a, now())?;
        let deadline = copy
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| match row {
                History::Memory { expires, .. } if !acknowledged.contains(&(i as u32)) => *expires,
                _ => None,
            })
            .min();
        Ok((!current.withdrawn.is_subset(acknowledged), deadline))
    }

    /// Returns true for a committed copy. For an absent copy, a signed
    /// withdrawal durably fences that seal before authorizing a replacement.
    pub(super) fn apply(&self, home: &Host, handoff: &Handoff) -> Result<bool, String> {
        let installed = home.change_assistant(&handoff.pins.home_id, |a| {
            // Reducing access must work after a profile or policy change.
            // No new content, grant, or model access travels this way.
            let index = if self.withdrawn.is_empty() {
                handoff.home_index(a)?
            } else {
                imports(a)?
            };
            if index.iter().any(|m| {
                m.route.home_id != a.id
                    || m.route.home != handoff.pins.home
                    || m.route.alfred != handoff.pins.alfred
            }) {
                return Err("Wrong Alfred archive owner".into());
            }
            let entry = index
                .iter()
                .find(|m| m.route == handoff.pins && m.digest == self.seal);
            if let Some(m) = entry {
                let archive = Archive::open(home)?;
                let copy = archive.load(m)?;
                if self.withdrawn.iter().any(|i| {
                    !matches!(
                        copy.rows.get(*i as usize),
                        Some(History::Memory { .. } | History::Withdrawn { .. })
                    )
                }) {
                    return Err("Invalid Alfred memory withdrawal".into());
                }
            } else if self.withdrawn.is_empty()
                || index.iter().any(|m| m.route.source == handoff.pins.source)
            {
                return Err("No matching committed Alfred copy".into());
            }
            if self.withdrawn.is_empty() {
                return Ok(true);
            }
            let mut saved = withdrawals(a)?;
            if let Some(previous) = saved.iter_mut().find(|w| w.seal == self.seal) {
                previous.withdrawn.extend(&self.withdrawn);
            } else if entry.is_some() || saved.len() < 256 {
                // Reserve one withdrawal per committed manifest, independent
                // of the limit on seals retired before their first delivery.
                saved.push(self.clone());
            } else {
                return Err("Alfred withdrawal ledger is full".into());
            }
            a.extra.insert(
                WITHDRAWALS.into(),
                serde_json::to_value(saved).map_err(|e| e.to_string())?,
            );
            Ok(entry.is_some())
        })?;

        // The earlier transaction invalidates open pages and masks stale
        // rows even if the process dies here. Retry cleanup before ACK.
        if !self.withdrawn.is_empty() {
            let _guard = crate::personal::authority_guard(home.store().folder());
            let mut archive = Archive::open(home)?;
            if let Some(copy) = archive
                .copies
                .iter_mut()
                .find(|s| s.manifest.route == handoff.pins && s.manifest.digest == self.seal)
            {
                let mut changed = false;
                for index in &self.withdrawn {
                    if let Some(row @ History::Memory { .. }) = copy.rows.get_mut(*index as usize) {
                        *row = History::Withdrawn {
                            digest: memory_digest(row)?,
                        };
                        changed = true;
                    }
                }
                if fingerprint(&copy.manifest, &copy.rows)? != self.seal {
                    return Err("Changed Alfred archive during withdrawal".into());
                }
                if changed {
                    archive.persist(home)?;
                }
            } else if installed {
                return Err("Missing Alfred archive during withdrawal".into());
            }
        }
        Ok(installed)
    }
}
