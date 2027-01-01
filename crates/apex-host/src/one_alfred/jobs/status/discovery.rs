//! Resolve one signed thread reference among current contributors to this chat.
//! Only per-stream digests travel during discovery. No peer ever receives
//! another computer's inventory. A successful match is a hint, not a grant.
use super::*;
use crate::personal::{authority_guard, now};

/// An in-memory round. Drop it on disconnect, timeout or membership change.
/// The next pass starts over from the protected chat and job ledger.
#[derive(Clone)]
pub struct Search {
    pub(super) note: Verified,
    pub(super) round: Id,
    head: Head,
    until: u64,
    peers: BTreeMap<Key, Scope>,
}

pub struct Located {
    pub(super) round: Id,
    pub(super) scope: Scope,
    pub(super) hint: Option<(Key, Platform)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Assigned,
    NoMatch,
    Ambiguous,
}

impl Search {
    pub fn endpoints(&self) -> impl Iterator<Item = &Key> {
        self.peers.keys()
    }

    pub fn request(&self) -> Key {
        self.note.digest
    }

    fn current(&self, home: &mut Replica<'_>, at: u64) -> Result<(), String> {
        if home.head() != self.head
            || at >= self.until
            || !at
                .checked_sub(self.note.issued)
                .is_some_and(|age| age < DAY)
        {
            return Err("Stale Alfred thread search".into());
        }
        home.check_message_origin(self.note.origin, self.note.head, true, at)
    }

    pub(super) fn with_current<T>(
        &self,
        queue: &queue::Home<'_>,
        roster: &mut Replica<'_>,
        peer: Key,
        scope: Scope,
        send: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = authority_guard(queue.host.store().folder());
        if self.peers.get(&peer) != Some(&scope) || roster.read_home()? != queue.owner {
            return Err("Wrong Alfred search peer".into());
        }
        self.note.check_waiting(queue.host, None, false)?;
        self.current(roster, now())?;
        send()
    }
}

/// Fresh on every stream, including on the same connection. Include the
/// assistant so a second Alfred with a matching room cannot be a candidate.
pub(super) fn token(binding: Key, assistant: &str, thread: &str) -> Key {
    let mut hash = Sha256::new();
    hash.update(b"apex.alfred.status.locate.v1");
    hash.update(binding);
    hash.update(Sha256::digest(assistant.as_bytes()));
    hash.update(thread.as_bytes());
    hash.finalize().into()
}

impl Local<'_> {
    /// Read file names only. The exact matching room still needs a fresh
    /// protected project, folder, budget and automatic read decision.
    pub(super) fn find(&self, binding: Key, wanted: Key) -> Result<Option<(String, Key)>, String> {
        if !self.available(now()) {
            return Ok(None);
        }
        let mut found = None;
        for id in self.host.store().room_ids()? {
            if (1..=queue::MAX_THREAD).contains(&id.len())
                && token(binding, &self.route.home_id, &id) == wanted
                && found.replace(id).is_some()
            {
                return Err("Ambiguous local Alfred thread".into());
            }
        }
        let Some(thread) = found else { return Ok(None) };
        Ok(self.candidate(&thread)?.map(|op| (thread, op)))
    }
}

pub struct Pending {
    pub ticket: Ticket,
    pub peer: Key,
    pub stopping: bool,
}

pub struct Schedule {
    pub waiting: Vec<Pending>,
    pub search: Option<Search>,
    // Clock skew or capacity can prevent planning a valid queued note.
    pub deferred: bool,
}

fn participants(
    home: &mut Replica<'_>,
    sources: &[Scope],
    at: u64,
) -> Result<BTreeMap<Key, Scope>, String> {
    let (_, members) = home.work_routes(at)?;
    let mut peers = BTreeMap::new();
    for scope in members.into_values().filter(|s| sources.contains(s)) {
        if peers
            .insert(home.work_endpoint(scope, at)?, scope)
            .is_some()
        {
            return Err("Duplicate Alfred endpoint".into());
        }
    }
    if peers.is_empty() {
        return Err("Missing Alfred chat participants".into());
    }
    Ok(peers)
}

impl queue::Home<'_> {
    /// The cursor rotates through unassigned requests independently of
    /// pending work. It has no authority and can be lost on restart.
    pub fn schedule(
        &self,
        home: &mut Replica<'_>,
        assistant: &str,
        after: Option<Key>,
        skipped: &mut BTreeMap<Key, Resolution>,
    ) -> Result<Schedule, String> {
        let mut unassigned = Vec::new();
        let mut sources = None;
        let (waiting, deferred) = self.reconcile(home, assistant, |_, note, _, imports| {
            sources.get_or_insert_with(|| imports.to_vec());
            unassigned.push(note.clone());
            Ok(Plan::Ask)
        })?;
        // Bound the continuation to unresolved rows still in the current
        // chat. A reset or a receipt may have removed some between passes.
        skipped.retain(|id, _| unassigned.iter().any(|n| n.digest == *id));
        if let Some(index) = unassigned.iter().position(|n| Some(n.digest) == after) {
            unassigned.rotate_left(index + 1);
        }
        let Some(note) = unassigned
            .into_iter()
            .find(|n| !skipped.contains_key(&n.digest))
        else {
            return Ok(Schedule {
                waiting,
                search: None,
                deferred,
            });
        };
        let at = now();
        let until = home
            .current_until(at)?
            .ok_or("Expired Alfred search membership")?;
        let peers = participants(
            home,
            &sources.ok_or("Missing Alfred chat contributors")?,
            at,
        )?;
        let search = Search {
            note,
            peers,
            head: home.head(),
            until,
            round: random_id()?,
        };
        Ok(Schedule {
            waiting,
            search: Some(search),
            deferred,
        })
    }

    /// No partial inventories. A stale reply, a duplicate peer, or a newer
    /// signed request for the same thread cannot supply a missing vote.
    pub fn finish_search(
        &self,
        home: &mut Replica<'_>,
        search: Search,
        results: Vec<Located>,
    ) -> Result<Resolution, String> {
        search.current(home, now())?;
        let mut missing: BTreeMap<_, _> = search.peers.values().map(|s| (s.machine, *s)).collect();
        let mut offers = Vec::new();
        let note = &search.note;
        for result in results {
            let scope = result.scope;
            if result.round != search.round || missing.remove(&scope.machine) != Some(scope) {
                return Err("Unexpected Alfred search result".into());
            }
            if let Some((operation, platform)) = result.hint {
                offers.push(Offer {
                    scope,
                    operation,
                    assistant: Sha256::digest(note.home_id.as_bytes()).into(),
                    machine: Machine {
                        id: scope.machine,
                        awake: true,
                        platform,
                        resources: BTreeMap::from([(resource(&note.thread), now())]),
                        capabilities: BTreeSet::new(),
                        accounts: BTreeSet::new(),
                    },
                });
            }
        }
        if !missing.is_empty() {
            return Err("Incomplete Alfred thread search".into());
        }
        let mut outcome = None;
        self.reconcile(home, &note.home_id, |home, pending, at, sources| {
            if pending.digest != note.digest {
                return Ok(Plan::Ask);
            }
            search.current(home, at)?;
            if participants(home, sources, at)? != search.peers {
                return Err("Changed Alfred chat participants".into());
            }
            let choice = plan(home, &offers, &pending.thread, pending.issued, at)?;
            outcome = Some(match &choice {
                Plan::Ask if offers.is_empty() => Resolution::NoMatch,
                Plan::Ask => Resolution::Ambiguous,
                Plan::Send(_) | Plan::Wait(_) => Resolution::Assigned,
            });
            Ok(choice)
        })?;
        outcome.ok_or_else(|| "Alfred thread search is no longer pending".into())
    }
}
