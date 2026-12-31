//! Move history without turning the old chat into fresh requests. These native
//! steps are deliberately unreachable from the command dispatcher. The caller
//! must hold the verified membership and transport throughout each step.
use crate::{
    authority_file::VersionedDocument,
    personal::{now, EventSource, EventState, PersonalAssistant},
    personal_worker::endpoint,
    Host,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const SOURCE: &str = "alfredHandoffV1";
const IMPORTS: &str = "alfredHistoryV1";
const DRAIN: u64 = 120_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const HISTORY: &str = "alfred-history-v1.json";
type Key = [u8; 32];

/// The persisted route is private. The native caller supplies pins and the
/// independently verified home model. Neither comes from the snapshot.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    alfred: [u8; 16],
    source: Key,
    home: Key,
    source_id: String,
    home_id: String,
}

pub struct Handoff {
    pins: Route,
    model: String,
}

impl Handoff {
    pub fn new(
        alfred: [u8; 16],
        source: Key,
        home: Key,
        source_id: String,
        home_id: String,
        model: String,
    ) -> Result<Self, String> {
        if model.trim().is_empty()
            || alfred == [0; 16]
            || source == home
            || source == [0; 32]
            || home == [0; 32]
            || [&source_id, &home_id]
                .iter()
                .any(|id| id.is_empty() || id.len() > 256)
        {
            return Err("Invalid Alfred handoff identities".into());
        }
        Ok(Self {
            pins: Route {
                alfred,
                source,
                home,
                source_id,
                home_id,
            },
            model,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    route: Route,
    turn: u64,
    revision: u64,
    count: usize,
    allowed: Vec<String>,
    digest: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum State {
    Leaving { route: Route, turn: u64, until: u64 },
    Sealed(Manifest),
    Joined(Manifest),
}

fn state(a: &PersonalAssistant) -> Result<Option<State>, String> {
    a.extra
        .get(SOURCE)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| "Unreadable Alfred handoff".into())
}

fn save(a: &mut PersonalAssistant, phase: State) -> Result<(), String> {
    a.extra.insert(
        SOURCE.into(),
        serde_json::to_value(phase).map_err(|e| e.to_string())?,
    );
    Ok(())
}

/// Unknown or malformed state must also suppress local reasoning on restart.
pub(crate) fn quiet(a: &PersonalAssistant) -> bool {
    a.extra.contains_key(SOURCE)
}

pub(crate) fn may_finish(a: &PersonalAssistant) -> bool {
    if !quiet(a) {
        return true;
    }
    let at = now();
    matches!(state(a),Ok(Some(State::Leaving { until, .. })) if at>0 && until.checked_sub(at).is_some_and(|remaining| (1..=DRAIN).contains(&remaining)))
}

pub(crate) fn client_extra(a: &PersonalAssistant) -> serde_json::Map<String, serde_json::Value> {
    let mut extra = a.extra.clone();
    extra.remove(SOURCE);
    extra.remove(IMPORTS);
    extra
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum History {
    Quote {
        id: String,
        role: String,
        at: u64,
        text: String,
    },
    Memory {
        id: String,
        at: u64,
        expires: Option<u64>,
        text: String,
    },
    // Kept distinct from quotes, approvals and executable events. Only a
    // request still awaiting its first answer may later be forwarded.
    Waiting {
        id: String,
        at: u64,
        text: String,
    },
    Interrupted {
        id: String,
        at: u64,
    },
    SavedReply {
        id: String,
        at: u64,
        text: String,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    manifest: Manifest,
    rows: Vec<History>,
}

fn fingerprint(manifest: &Manifest, rows: &[History]) -> Result<Key, String> {
    let data = serde_json::to_vec(&(
        "apex.alfred.history.v1",
        &manifest.route,
        manifest.turn,
        manifest.revision,
        &manifest.allowed,
        rows,
    ))
    .map_err(|e| e.to_string())?;
    if data.len() > MAX_BYTES {
        return Err("Alfred history exceeds the local staging limit".into());
    }
    Ok(Sha256::digest(data).into())
}

fn check_source(a: &PersonalAssistant) -> Result<(), String> {
    if a.archived_at.is_some() || a.privacy.local_only {
        return Err("Archived and local-only assistants stay on this computer".into());
    }
    Ok(())
}

fn capture(a: &PersonalAssistant, route: &Route, turn: u64, at: u64) -> Result<Snapshot, String> {
    check_source(a)?;
    let mut rows = Vec::new();
    let prefix = route
        .source
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect::<String>();
    for m in &a.messages {
        rows.push(History::Quote {
            id: format!("{prefix}/message/{}", m.id),
            role: m.role.clone(),
            at: m.at,
            text: m.text.clone(),
        });
    }
    for f in a.facts.iter().filter(|f| f.current(at)) {
        rows.push(History::Memory {
            id: format!("{prefix}/memory/{}", f.id),
            at: f.created_at,
            expires: f.expires_at,
            text: f.text.clone(),
        });
    }
    for e in &a.events {
        let EventSource::Human { text, view_context } = &e.source else {
            continue;
        };
        if !matches!(
            e.state,
            EventState::Received | EventState::Processing | EventState::Held
        ) {
            continue;
        }
        let id = format!("{prefix}/event/{}", e.id);
        let at = e.received_at;
        rows.push(if let Some(saved) = &e.saved_reply {
            History::SavedReply {
                id,
                at,
                text: saved.reply.clone(),
            }
        } else if e.admin_started
            || e.computer_started
            || e.state == EventState::Held
            || view_context.is_some()
            || e.spend_approved
        {
            History::Interrupted { id, at }
        } else {
            History::Waiting {
                id,
                at,
                text: text.clone(),
            }
        });
    }
    let allowed = a.privacy.allowed_endpoints.clone();
    let mut manifest = Manifest {
        route: route.clone(),
        turn,
        revision: a.revision,
        count: rows.len(),
        allowed,
        digest: [0; 32],
    };
    manifest.digest = fingerprint(&manifest, &rows)?;
    Ok(Snapshot { manifest, rows })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u32,
    copies: Vec<Snapshot>,
}

impl VersionedDocument for Archive {}

impl Archive {
    fn open(host: &Host) -> Result<Self, String> {
        Self::read_optional(&host.store().root().join(HISTORY))
            .map_err(|e| e.to_string())
            .map(|saved| {
                saved.unwrap_or(Self {
                    version: 1,
                    copies: Vec::new(),
                })
            })
    }

    fn load(&self, expected: &Manifest) -> Result<&Snapshot, String> {
        let s = self
            .copies
            .iter()
            .find(|s| s.manifest == *expected)
            .ok_or("Missing Alfred history")?;
        if s.rows.len() != expected.count || fingerprint(expected, &s.rows)? != expected.digest {
            return Err("Alfred history does not match its saved fingerprint".into());
        }
        Ok(s)
    }

    // Called inside the protected personal transaction. The immutable copy
    // comes first. Only a committed pointer makes it readable or authoritative.
    fn stage(host: &Host, copy: &Snapshot) -> Result<(), String> {
        let mut archive = Self::open(host)?;
        if archive.copies.iter().any(|s| s.manifest == copy.manifest) {
            archive.load(&copy.manifest)?;
            return Ok(());
        }
        archive.copies.push(copy.clone());
        archive
            .write_checked(&host.store().root().join(HISTORY), |bytes| {
                if bytes.len() > MAX_BYTES {
                    return Err(std::io::Error::other("Alfred history is full"));
                }
                Ok(())
            })
            .map_err(|e| e.to_string())
    }
}

fn imports(a: &PersonalAssistant) -> Result<Vec<Manifest>, String> {
    a.extra
        .get(IMPORTS)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map(|v| v.unwrap_or_default())
        .map_err(|_| "Unreadable shared history index".into())
}

pub(crate) fn has_history(a: &PersonalAssistant) -> bool {
    a.extra.contains_key(IMPORTS)
}

/// The original per-machine restrictions outlive changes to the home model
/// or settings. An empty endpoint list means unrestricted access.
pub(crate) fn check_privacy(a: &PersonalAssistant) -> Result<(), String> {
    if !has_history(a) {
        return Ok(());
    }
    for m in imports(a)? {
        if m.allowed.is_empty() {
            continue;
        }
        let allowed = &a.privacy.allowed_endpoints;
        if allowed.is_empty()
            || allowed.iter().any(|host| {
                !m.allowed
                    .iter()
                    .any(|saved| saved.trim().eq_ignore_ascii_case(host.trim()))
            })
        {
            return Err("This change would widen a shared Alfred's model access".into());
        }
        if let Some(profile) = &a.profile {
            intersection(allowed, &m.allowed, &endpoint(profile))?;
        }
    }
    Ok(())
}

/// The home creates this value only after its index commits. The eventual
/// transport adapter must authenticate the home and the exact final manifest.
pub struct Done(Manifest);

/// Opaque until a native transport verifies both the peer and the digest.
/// Decoding a stored snapshot alone cannot authorize an installation.
pub struct Transfer(Snapshot);

impl Handoff {
    /// Commit the fence before taking the final snapshot. Idempotent after
    /// lost success. Normal local schedules and controls are not paused.
    pub fn leave(&self, source: &Host) -> Result<u64, String> {
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            intersection(&a.privacy.allowed_endpoints, &[], &self.model)?;
            match state(a)? {
                Some(State::Leaving { route, turn, .. }) if route == self.pins => return Ok(turn),
                None if imports(a)?.is_empty() => (),
                _ => return Err("This assistant already has a home".into()),
            }
            let turn = a.revision.checked_add(1).ok_or("Alfred turn exhausted")?;
            save(
                a,
                State::Leaving {
                    route: self.pins.clone(),
                    turn,
                    until: now().saturating_add(DRAIN),
                },
            )?;
            Ok(turn)
        })
    }

    /// Drain writers, then freeze the exact copy so messages received while
    /// disconnected stay in the local queue instead of changing the final hash.
    pub fn seal(&self, source: &Host, turn: u64, call_active: bool) -> Result<Transfer, String> {
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            intersection(&a.privacy.allowed_endpoints, &[], &self.model)?;
            let at = now();
            let until = match state(a)? {
                Some(State::Leaving {
                    route,
                    turn: t,
                    until,
                }) if route == self.pins && t == turn => until,
                Some(State::Sealed(m)) if m.route == self.pins && m.turn == turn => {
                    let archive = Archive::open(source)?;
                    let original = archive.load(&m)?;
                    if a.privacy.allowed_endpoints != original.manifest.allowed {
                        return Err("Alfred privacy changed after the final copy".into());
                    }
                    return Ok(Transfer(original.clone()));
                }
                _ => return Err("Stale Alfred handoff".into()),
            };
            if call_active
                || (at < until
                    && a.events.iter().any(|e| {
                        e.state == EventState::Processing
                            && matches!(
                                e.source,
                                EventSource::Human { .. } | EventSource::Internal { .. }
                            )
                    }))
            {
                return Err("Waiting for Alfred to finish".into());
            }
            let copy = capture(a, &self.pins, turn, at)?;
            Archive::stage(source, &copy)?;
            save(a, State::Sealed(copy.manifest.clone()))?;
            Ok(Transfer(copy))
        })
    }

    pub fn install(&self, home: &Host, transfer: &Transfer) -> Result<Done, String> {
        let copy = &transfer.0;
        let m = &copy.manifest;
        if m.route != self.pins
            || m.turn == 0
            || m.revision < m.turn
            || m.count != copy.rows.len()
            || fingerprint(m, &copy.rows)? != m.digest
        {
            return Err("Wrong or incomplete Alfred handoff".into());
        }
        home.change_assistant(&self.pins.home_id, |a| {
            check_source(a)?;
            intersection(&a.privacy.allowed_endpoints, &[], &self.model)?;
            if quiet(a) {
                return Err("Alfred is moving".into());
            }
            let mut index = imports(a)?;
            if index.iter().any(|previous| {
                previous.route.alfred != self.pins.alfred
                    || previous.route.home != self.pins.home
                    || (previous.route.source == self.pins.source && previous != m)
            }) {
                return Err("Conflicting Alfred history".into());
            }
            let model = endpoint(a.profile.as_ref().ok_or("Alfred needs a home model")?);
            if !model.eq_ignore_ascii_case(&self.model) {
                return Err("The verified home model changed".into());
            }
            let allowed =
                intersection(&a.privacy.allowed_endpoints, &copy.manifest.allowed, &model)?;
            Archive::stage(home, copy)?;
            if !index.contains(m) {
                index.push(m.clone());
                a.extra.insert(
                    IMPORTS.into(),
                    serde_json::to_value(index).map_err(|e| e.to_string())?,
                );
            }
            a.privacy.allowed_endpoints = allowed;
            Ok(Done(m.clone()))
        })
    }

    pub fn joined(&self, source: &Host, done: &Done) -> Result<(), String> {
        source.change_assistant(&self.pins.source_id, |a| match state(a)? {
            Some(State::Sealed(m) | State::Joined(m)) if m == done.0 && m.route == self.pins => {
                save(a, State::Joined(m))
            }
            _ => Err("Alfred home receipt is for a different handoff".into()),
        })
    }
}

fn intersection(first: &[String], second: &[String], model: &str) -> Result<Vec<String>, String> {
    let mut result: Option<BTreeSet<String>> = None;
    for list in [first, second].into_iter().filter(|list| !list.is_empty()) {
        let hosts: BTreeSet<_> = list.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
        if !hosts.contains(&model.to_ascii_lowercase()) {
            return Err("This model cannot read the shared conversation".into());
        }
        result = Some(match result {
            None => hosts,
            Some(set) => set.intersection(&hosts).cloned().collect(),
        });
    }
    Ok(result.unwrap_or_default().into_iter().collect())
}

/// Archive rows have no message, event, tool or approval conversion. A
/// reader must be authorized on each page by the native read session.
pub struct Page {
    pub quotes: Vec<History>,
    pub memories: Vec<History>,
}

pub fn page(
    home: &Host,
    id: &str,
    from: usize,
    size: usize,
    authorize: impl FnOnce() -> Result<(), String>,
) -> Result<Page, String> {
    if !(1..=100).contains(&size) {
        return Err("Invalid history page size".into());
    }
    let _guard = crate::personal::authority_guard(home.store().folder());
    let doc = home.store().personal()?.ok_or("Missing Alfred")?;
    let a = doc
        .assistants
        .iter()
        .find(|a| a.id == id)
        .ok_or("Missing Alfred")?;
    check_source(a)?;
    if quiet(a) {
        return Err("Alfred is moving".into());
    }
    let model = endpoint(a.profile.as_ref().ok_or("Missing home model")?);
    let archive = Archive::open(home)?;
    let at = now();
    let mut quotes = Vec::new();
    let mut memories = BTreeMap::new();
    for m in imports(a)? {
        if m.route.home_id != id {
            return Err("Mismatched history index".into());
        }
        let copy = archive.load(&m)?;
        intersection(&a.privacy.allowed_endpoints, &copy.manifest.allowed, &model)?;
        for row in &copy.rows {
            match row {
                History::Quote { id, at, .. } | History::SavedReply { id, at, .. } => {
                    quotes.push((*at, id, row))
                }
                History::Memory {
                    id,
                    at: created,
                    expires,
                    text,
                } if expires.is_none_or(|limit| at < limit) => {
                    let candidate = (*created, id, row);
                    let kept = memories.entry(text).or_insert(candidate);
                    if (kept.0, kept.1) < (candidate.0, candidate.1) {
                        *kept = candidate
                    }
                }
                _ => (),
            }
        }
    }
    quotes.sort_by_key(|(at, id, _)| (*at, *id));
    let mut memories = memories.into_values().collect::<Vec<_>>();
    memories.sort_by_key(|(at, id, _)| (std::cmp::Reverse(*at), *id));
    let quotes = quotes
        .into_iter()
        .skip(from)
        .take(size)
        .map(|(_, _, row)| row.clone())
        .collect();
    let memories = memories
        .into_iter()
        .skip(from)
        .take(size)
        .map(|(_, _, row)| row.clone())
        .collect();
    authorize()?;
    Ok(Page { quotes, memories })
}

#[cfg(test)]
mod tests;
