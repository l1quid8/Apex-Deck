//! Only successful signature checks may be reused, briefly, for unchanged files.
use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

/// How long a check stands in for the next one. It covers what a file's identity
/// cannot show, all of which takes an administrator to do.
const KEPT: Duration = Duration::from_secs(60);

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct ModuleIdentity {
    pub volume: u64,
    pub id: [u8; 16],
    pub changed: i64,
    pub written: i64,
    pub size: u64,
}

pub(crate) struct SignatureCache<K> {
    entries: HashMap<K, Instant>,
}

impl<K> Default for SignatureCache<K> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> SignatureCache<K> {
    fn holds(&mut self, key: &K, now: Instant) -> bool {
        self.entries.retain(|_, checked| {
            now.checked_duration_since(*checked)
                .is_some_and(|age| age < KEPT)
        });
        self.entries.contains_key(key)
    }
    fn keep(&mut self, key: K, now: Instant) {
        // Bounded even when many distinct modules are presented. Eviction only
        // causes another verification; it cannot confer trust on a new file.
        if self.entries.len() >= 256 {
            self.entries.clear();
        }
        self.entries.insert(key, now);
    }
    /// For a file the caller holds open against writes until this returns.
    #[cfg(any(windows, test))]
    pub(crate) fn verify(
        &mut self,
        key: K,
        now: Instant,
        verify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.holds(&key, now) {
            return Ok(());
        }
        verify()?;
        self.keep(key, now);
        Ok(())
    }
    /// For files that could change while they are being verified: a success is
    /// kept only if `identity` answers the same before and after. While it
    /// answers None, every call verifies.
    pub(crate) fn verify_unchanged(
        &mut self,
        now: Instant,
        identity: impl Fn() -> Option<K>,
        verify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let before = identity();
        if before.as_ref().is_some_and(|key| self.holds(key, now)) {
            return Ok(());
        }
        verify()?;
        if let Some(key) = before {
            if identity().as_ref() == Some(&key) {
                self.keep(key, now);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key() -> ModuleIdentity {
        ModuleIdentity {
            volume: 1,
            id: [2; 16],
            changed: 3,
            written: 4,
            size: 5,
        }
    }

    #[test]
    fn unchanged_file_reuses_verification_but_changes_require_it_again() {
        let mut cache = SignatureCache::default();
        let now = Instant::now();
        cache.verify(key(), now, || Ok(())).unwrap();
        cache
            .verify(key(), now, || Err("unchanged file was reverified".into()))
            .unwrap();
        for changed in [
            ModuleIdentity {
                id: [9; 16],
                ..key()
            },
            ModuleIdentity { volume: 9, ..key() },
            ModuleIdentity {
                changed: 9,
                ..key()
            },
            ModuleIdentity {
                written: 9,
                ..key()
            },
            ModuleIdentity { size: 9, ..key() },
        ] {
            assert!(cache
                .verify(changed, now, || Err("must reverify".into()))
                .is_err());
        }
    }

    #[test]
    fn failures_are_not_cached_and_successes_expire() {
        let mut cache = SignatureCache::default();
        let now = Instant::now();
        assert!(cache.verify(key(), now, || Err("invalid".into())).is_err());
        cache.verify(key(), now, || Ok(())).unwrap();
        assert!(cache
            .verify(key(), now + Duration::from_secs(60), || Err(
                "expired".into()
            ))
            .is_err());
        assert!(cache
            .verify(key(), now, || Err("expired entry was removed".into()))
            .is_err());
    }

    #[test]
    fn cache_is_bounded() {
        let mut cache = SignatureCache::default();
        for volume in 0..300 {
            cache
                .verify(
                    ModuleIdentity { volume, ..key() },
                    Instant::now(),
                    || Ok(()),
                )
                .unwrap();
        }
        assert!(cache.entries.len() <= 256);
    }
}
