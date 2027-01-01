//! Move history without turning the old chat into fresh requests. These native
//! steps are deliberately unreachable from the command dispatcher. The caller
//! must hold the verified membership and transport throughout each step.
use crate::{
    authority_file::VersionedDocument,
    personal::{now, EventSource, EventState, PersonalAssistant, PersonalEvent},
    personal_worker::{endpoint, reply_details::is_voice_request},
    Host,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const SOURCE: &str = "alfredHandoffV1";
const IMPORTS: &str = "alfredHistoryV1";
const INBOX: &str = "alfredInboxV1";
const DRAIN: u64 = 120_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PROOF: usize = 16 * 1024;
pub const MAX_PACKET: usize = MAX_BYTES + MAX_PROOF;
const HISTORY: &str = "alfred-history-v1.json";
type Key = [u8; 32];

mod chat;
mod exchange;
mod memory;
pub(super) use chat::status_request;
pub(crate) use chat::{answering, new_conversation, recover as recover_chat};
pub use chat::{
    catchup_page, HomeChat, MessageRef, ReplyProvider, ReplyStep, MAX_CATCHUP_EXCHANGES,
};
use exchange::Cursor;
pub use exchange::{Channel, Prepared, Side};

/// Native code must establish these pins independently of any received copy.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub alfred: [u8; 16],
    pub agreement: [u8; 16],
    pub source: Key,
    pub home: Key,
    pub source_id: String,
    pub home_id: String,
    pub model: String,
}

pub struct Handoff {
    pins: Route,
}

impl Handoff {
    pub fn new(
        alfred: [u8; 16],
        agreement: [u8; 16],
        source: Key,
        home: Key,
        source_id: String,
        home_id: String,
        model: String,
    ) -> Result<Self, String> {
        if model.trim().is_empty()
            || model.len() > 256
            || alfred == [0; 16]
            || agreement == [0; 16]
            || source == home
            || source == [0; 32]
            || home == [0; 32]
            || [&source_id, &home_id]
                .iter()
                .any(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Err("Invalid Alfred handoff identities".into());
        }
        Ok(Self {
            pins: Route {
                alfred,
                agreement,
                source,
                home,
                source_id,
                home_id,
                model,
            },
        })
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    route: Route,
    turn: u64,
    revision: u64,
    through_event: u64,
    count: usize,
    allowed: Vec<String>,
    digest: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum State {
    Leaving {
        route: Route,
        turn: u64,
        until: u64,
    },
    Sealed(Manifest),
    // A removal was acknowledged while sharing was restricted. This is
    // neither a grant to join nor permission to replace the original seal.
    Restricted {
        manifest: Manifest,
        withdrawn: BTreeSet<u32>,
    },
    Joined {
        manifest: Manifest,
        delivered: Option<Cursor>,
        pending: Option<Cursor>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        withdrawn: BTreeSet<u32>,
    },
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

/// Event retention already preserves the corresponding stop proof for
/// referenced events. Release this pin only once the home has answered.
pub(crate) fn pending_event(a: &PersonalAssistant) -> Option<String> {
    match state(a).ok()?? {
        State::Joined {
            pending: Some(cursor),
            ..
        } => Some(format!("pe-{}", cursor.event)),
        _ => None,
    }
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
    extra.remove("ownerTransferCreator");
    extra.remove(SOURCE);
    extra.remove(IMPORTS);
    extra.remove(INBOX);
    extra.remove(chat::OUTBOX);
    extra.remove(chat::CHAT);
    extra.remove(memory::WITHDRAWALS);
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
    /// Home archive only. Preserves the signed seal after retiring a fact.
    Withdrawn {
        digest: String,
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

fn memory_digest(row: &History) -> Result<String, String> {
    let bytes = serde_json::to_vec(row).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn fingerprint(manifest: &Manifest, rows: &[History]) -> Result<Key, String> {
    // Bind each memory individually. A withdrawal replaces the text with
    // its commitment without changing the identity of the whole transfer.
    let committed = rows
        .iter()
        .map(|row| match row {
            History::Memory { .. } => Ok(std::borrow::Cow::Owned(History::Withdrawn {
                digest: memory_digest(row)?,
            })),
            _ => Ok(std::borrow::Cow::Borrowed(row)),
        })
        .collect::<Result<Vec<_>, String>>()?;
    let data = serde_json::to_vec(&(
        "apex.alfred.history.v2",
        &manifest.route,
        manifest.turn,
        manifest.revision,
        manifest.through_event,
        manifest.count,
        &manifest.allowed,
        committed,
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

/// Local jobs may only use a route whose exact home receipt committed here.
pub(crate) fn joined_route(a: &PersonalAssistant) -> Result<Route, String> {
    check_source(a)?;
    match state(a)? {
        Some(State::Joined { manifest, .. })
            if manifest.route.source_id == a.id
                && manifest.allowed == a.privacy.allowed_endpoints =>
        {
            Ok(manifest.route)
        }
        _ => Err("Alfred has no current joined route".into()),
    }
}

// A restart can leave an attempted event in Received. Only untouched, plain
// chat is eligible. Calls, SMS and answers bound to a draft stay local.
fn untouched(a: &PersonalAssistant, e: &PersonalEvent) -> bool {
    e.state == EventState::Received
        && e.attempts == 0
        && !e.admin_started
        && !e.computer_started
        && !e.spend_approved
        && e.saved_reply.is_none()
        && e.error.is_none()
        && !is_voice_request(&e.request_id)
        && !e.request_id.starts_with("sendblue:")
        && !e.request_id.starts_with("internal:")
        && matches!(
            e.source,
            EventSource::Human {
                view_context: None,
                ..
            }
        )
        && !crate::personal::controls::draft::bound(a, e)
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
        let EventSource::Human { text, .. } = &e.source else {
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
        } else if !untouched(a, e) {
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
        through_event: a.counters.event,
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
        if let Some(stored) = archive.copies.iter().find(|s| s.manifest == copy.manifest) {
            return if stored.rows == copy.rows {
                Ok(())
            } else {
                Err("Conflicting staged history".into())
            };
        }
        // A source only stages in Leaving. A home has already rejected
        // a conflicting committed manifest. Any prior copy for this exact
        // route is therefore retired or left by an interrupted save. Replace
        // it in the same atomic write so a retry needs no extra capacity.
        archive
            .copies
            .retain(|s| s.manifest.route != copy.manifest.route);
        archive.copies.push(copy.clone());
        archive.persist(host)
    }

    fn persist(&self, host: &Host) -> Result<(), String> {
        self.write_checked(&host.store().root().join(HISTORY), |bytes| {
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

impl Handoff {
    /// Commit the fence before taking the final snapshot. Idempotent after
    /// lost success. Normal local schedules and controls are not paused.
    fn leave(&self, source: &Host) -> Result<u64, String> {
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            intersection(&a.privacy.allowed_endpoints, &[], &self.pins.model)?;
            match state(a)? {
                Some(State::Leaving { route, turn, .. }) if route == self.pins => return Ok(turn),
                Some(State::Sealed(m) | State::Joined { manifest: m, .. })
                    if m.route == self.pins && m.allowed == a.privacy.allowed_endpoints =>
                {
                    return Ok(m.turn)
                }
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
    fn seal(&self, source: &Host, turn: u64, call_active: bool) -> Result<Snapshot, String> {
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            intersection(&a.privacy.allowed_endpoints, &[], &self.pins.model)?;
            let at = now();
            let until = match state(a)? {
                Some(State::Leaving {
                    route,
                    turn: t,
                    until,
                }) if route == self.pins && t == turn => until,
                Some(State::Sealed(m)) if m.route == self.pins && m.turn == turn => {
                    let archive = Archive::open(source)?;
                    let mut original = archive.staged(&m)?;
                    if a.privacy.allowed_endpoints != original.manifest.allowed {
                        return Err("Alfred privacy changed after the final copy".into());
                    }
                    original.require_current(a, at)?;
                    return Ok(original);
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
            Archive::stage(source, &copy.references())?;
            save(a, State::Sealed(copy.manifest.clone()))?;
            Ok(copy)
        })
    }

    fn install(&self, home: &Host, copy: &Snapshot) -> Result<(), String> {
        let m = &copy.manifest;
        if m.route != self.pins
            || m.turn == 0
            || m.revision < m.turn
            || m.count != copy.rows.len()
            || copy
                .rows
                .iter()
                .any(|row| matches!(row, History::Withdrawn { .. }))
            || fingerprint(m, &copy.rows)? != m.digest
        {
            return Err("Wrong or incomplete Alfred handoff".into());
        }
        home.change_assistant(&self.pins.home_id, |a| {
            let mut index = self.home_index(a)?;
            if !index.contains(m) && memory::withdrawals(a)?.iter().any(|w| w.seal == m.digest) {
                return Err("This Alfred transfer was retired before it arrived".into());
            }
            if index
                .iter()
                .any(|previous| previous.route.source == self.pins.source && previous != m)
            {
                return Err("Conflicting Alfred history".into());
            }
            let allowed = intersection(&a.privacy.allowed_endpoints, &m.allowed, &self.pins.model)?;
            Archive::stage(home, copy)?;
            if !index.contains(m) {
                index.push(m.clone());
                a.extra.insert(
                    IMPORTS.into(),
                    serde_json::to_value(index).map_err(|e| e.to_string())?,
                );
            }
            a.privacy.allowed_endpoints = allowed;
            Ok(())
        })
    }

    fn home_index(&self, a: &PersonalAssistant) -> Result<Vec<Manifest>, String> {
        check_source(a)?;
        intersection(&a.privacy.allowed_endpoints, &[], &self.pins.model)?;
        let model = endpoint(a.profile.as_ref().ok_or("Alfred needs a home model")?);
        if quiet(a) || !model.eq_ignore_ascii_case(&self.pins.model) {
            return Err("The verified Alfred home changed".into());
        }
        let index = imports(a)?;
        if index.iter().any(|m| {
            m.route.alfred != self.pins.alfred
                || m.route.home != self.pins.home
                || m.route.home_id != a.id
        }) {
            return Err("Conflicting Alfred history".into());
        }
        Ok(index)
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
    revision: u64,
    id: String,
    folder: std::path::PathBuf,
}

impl Page {
    /// Recheck before each non-blocking write. The caller also checks the
    /// current reader and connection, and must not re-enter the Host in send.
    pub fn with_current<T>(
        &self,
        home: &Host,
        id: &str,
        send: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = crate::personal::authority_guard(home.store().folder());
        let doc = home.store().personal()?.ok_or("Missing Alfred")?;
        let a = doc
            .assistants
            .iter()
            .find(|a| a.id == id)
            .ok_or("Missing Alfred")?;
        check_source(a)?;
        check_privacy(a)?;
        if self.folder != home.store().folder()
            || self.id != id
            || a.revision != self.revision
            || quiet(a)
            || self.memories.iter().any(
                |r| matches!(r, History::Memory { expires: Some(limit), .. } if now() >= *limit),
            )
        {
            return Err("Stale Alfred history page".into());
        }
        send()
    }
}

/// A departure retires the original agreement's facts, even if the same
/// service rejoins later. Its quotes and model restrictions stay archived.
pub fn page(
    home: &Host,
    id: &str,
    from: usize,
    size: usize,
    roster: &mut apex_provenance::alfred_membership::roster::Replica<'_>,
) -> Result<Page, String> {
    use apex_provenance::alfred_membership::roster::work::Scope;

    let (_, members) = roster.work_routes(now())?;
    read_page(
        home,
        id,
        from,
        size,
        chat::ChatSelection::History,
        |route| {
            members.get(&route.source)
                == Some(&Scope {
                    alfred: route.alfred,
                    home: route.home,
                    machine: route.source,
                    agreement: route.agreement,
                })
        },
        |alfred, key, index, withdrawals| {
            if roster.read_home()? != (alfred, key) || roster.current_until(now())?.is_none() {
                return Err("Wrong Alfred history for this home or expired membership".into());
            }
            for manifest in index {
                memory::check_withdrawals(roster, manifest, withdrawals)?;
            }
            Ok(())
        },
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn fixture_page(
    home: &Host,
    id: &str,
    from: usize,
    size: usize,
    authorize: impl FnOnce([u8; 16], Key) -> Result<(), String>,
) -> Result<Page, String> {
    read_page(
        home,
        id,
        from,
        size,
        chat::ChatSelection::History,
        |_| true,
        |alfred, key, _, _| authorize(alfred, key),
    )
}

/// Select the exact committed question and answer, even when they span
/// history pages. Both remain inert quotes. No memory accompanies them.
pub fn exchange_page(
    home: &Host,
    id: &str,
    message: MessageRef,
    authorize: impl FnOnce([u8; 16], Key) -> Result<(), String>,
) -> Result<Page, String> {
    read_page(
        home,
        id,
        0,
        2,
        chat::ChatSelection::Exact(message),
        |_| false,
        |alfred, key, _, _| authorize(alfred, key),
    )
}

fn read_page(
    home: &Host,
    id: &str,
    from: usize,
    size: usize,
    selection: chat::ChatSelection,
    current_source: impl Fn(&Route) -> bool,
    authorize: impl FnOnce([u8; 16], Key, &[Manifest], &[memory::Reconcile]) -> Result<(), String>,
) -> Result<Page, String> {
    let limit = if matches!(selection, chat::ChatSelection::Catchup) {
        2 * MAX_CATCHUP_EXCHANGES
    } else {
        100
    };
    if !(1..=limit).contains(&size) {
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
    check_privacy(a)?;
    if quiet(a) {
        return Err("Alfred is moving".into());
    }
    let model = endpoint(a.profile.as_ref().ok_or("Missing home model")?);
    let archive = Archive::open(home)?;
    let at = now();
    let mut quotes = Vec::new();
    let mut memories = BTreeMap::new();
    let index = imports(a)?;
    let withdrawals = memory::withdrawals(a)?;
    let scope = &index.first().ok_or("Missing Alfred history")?.route;
    let full_history = matches!(selection, chat::ChatSelection::History);
    let mut waiting = selection.quotes(a, &index)?;
    if full_history {
        waiting.extend(exchange::quotes(a, &index)?);
    }
    for m in &index {
        if m.route.home_id != id || m.route.alfred != scope.alfred || m.route.home != scope.home {
            return Err("Mismatched history index".into());
        }
        let copy = archive.load(m)?;
        intersection(&a.privacy.allowed_endpoints, &copy.manifest.allowed, &model)?;
        // A targeted read still verifies every committed archive and its
        // restrictions, but never selects its quotes or facts for delivery.
        if !full_history {
            continue;
        }
        // Filter before deduplication and pagination, so an inactive
        // source cannot hide a matching fact from an active computer.
        let include_memories = current_source(&m.route);
        let withdrawn = withdrawals.iter().find(|w| w.seal == m.digest);
        for (position, row) in copy.rows.iter().enumerate() {
            match row {
                History::Quote { id, at, .. } | History::SavedReply { id, at, .. } => {
                    quotes.push((*at, false, id, row))
                }
                History::Memory {
                    id,
                    at: created,
                    expires,
                    text,
                } if include_memories
                    && at > 0
                    && expires.is_none_or(|limit| at < limit)
                    && !withdrawn.is_some_and(|w| w.withdrawn.contains(&(position as u32))) =>
                {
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
    for row in &waiting {
        if let History::Quote { id, at, .. } = row {
            quotes.push((*at, true, id, row));
        }
    }
    // Preserve the source sequence on timestamp ties. Keep the stable ID
    // intact and order pe-9 before pe-10, including across page boundaries.
    quotes.sort_by_key(|&(at, forwarded, id, _)| {
        let (origin, sequence) = id
            .rsplit_once('-')
            .and_then(|(prefix, suffix)| suffix.parse::<u64>().ok().map(|n| (prefix, n)))
            .unwrap_or((id.as_str(), 0));
        (at, forwarded, origin, sequence, id)
    });
    let mut memories = memories.into_values().collect::<Vec<_>>();
    memories.sort_by_key(|(at, id, _)| (std::cmp::Reverse(*at), *id));
    let quotes = quotes
        .into_iter()
        .skip(from)
        .take(size)
        .map(|(_, _, _, row)| row.clone())
        .collect();
    let memories = memories
        .into_iter()
        .skip(from)
        .take(size)
        .map(|(_, _, row)| row.clone())
        .collect();
    authorize(scope.alfred, scope.home, &index, &withdrawals)?;
    Ok(Page {
        quotes,
        memories,
        id: id.into(),
        revision: a.revision,
        folder: home.store().folder().to_owned(),
    })
}

#[cfg(test)]
mod tests;
