//! Only the staged native adapter holds a Channel. Never install plain
//! snapshots, acknowledge an uncommitted write, or dispatch a forwarded line.
use super::memory::Reconcile;
use super::*;
use apex_provenance::{
    alfred_membership::roster::{Head, Link, Replica},
    verify, Signed, DOMAIN,
};
use serde_json::{json, Value};

const SEND: &str = "alfred.handoff.send.v1";
const COMMIT: &str = "alfred.handoff.committed.v1";
const CHECK: &str = "alfred.handoff.check.v1";
const RETIRED: &str = "alfred.handoff.retired.v1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Source,
    Home,
}

type Check<'a> =
    dyn FnMut(Side, &Route, Key, Option<Head>, Option<&Reconcile>) -> Result<(), String> + 'a;

/// Use inside the current roster transaction. Obtain peer and binding from
/// the same live connection as the Link. Do not send until the journal saves.
pub struct Channel<'a> {
    binding: Key,
    queued_only: bool,
    check: Box<Check<'a>>,
}

impl<'a> Channel<'a> {
    pub fn linked(roster: &'a mut Replica<'_>, link: &'a Link, peer: Key, binding: Key) -> Self {
        Self::linked_at(roster, link, peer, binding, now)
    }

    /// The reconnect service may only exchange already joined traffic.
    /// It cannot acquire ownership or send a snapshot, even on a race.
    pub fn queued(mut self) -> Self {
        self.queued_only = true;
        self
    }

    pub(crate) fn linked_at(
        roster: &'a mut Replica<'_>,
        link: &'a Link,
        peer: Key,
        binding: Key,
        clock: fn() -> u64,
    ) -> Self {
        Self {
            binding,
            queued_only: false,
            check: Box::new(move |side, pins, exporter, issued, withdrawal| {
                let scope =
                    roster.check_work_link(link, peer, exporter, side == Side::Home, clock())?;
                if scope.alfred != pins.alfred
                    || scope.agreement != pins.agreement
                    || scope.machine != pins.source
                    || scope.home != pins.home
                {
                    return Err("Wrong Alfred handoff agreement".into());
                }
                if let Some(head) = issued {
                    roster.check_message_origin(scope, head, side == Side::Home, clock())?;
                }
                if let Some(check) = withdrawal {
                    roster.protect_withdrawal(check.seal, &check.withdrawn)?;
                }
                Ok(())
            }),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture(
        binding: Key,
        mut check: impl FnMut(Side, &Route, Key) -> Result<(), String> + 'a,
    ) -> Self {
        Self {
            binding,
            queued_only: false,
            check: Box::new(move |side, route, binding, _, _| check(side, route, binding)),
        }
    }

    fn authorize(&mut self, side: Side, pins: &Route) -> Result<(), String> {
        self.check_origin(side, pins, None)
    }

    pub(super) fn check_origin(
        &mut self,
        side: Side,
        pins: &Route,
        issued: Option<Head>,
    ) -> Result<(), String> {
        if self.binding == [0; 32] {
            return Err("Missing Alfred channel binding".into());
        }
        (self.check)(side, pins, self.binding, issued, None)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    pub(super) event: u64,
    digest: Key,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Forward {
    seal: Key,
    after: u64,
    event: u64,
    at: u64,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Key>,
}

impl Forward {
    fn cursor(&self) -> Result<Cursor, String> {
        if let Some(digest) = self.stopped {
            if !self.text.is_empty() || self.at != 0 {
                return Err("A stopped message cannot carry text".into());
            }
            return Ok(Cursor {
                event: self.event,
                digest,
            });
        }
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Ok(Cursor {
            event: self.event,
            digest: Sha256::digest(bytes).into(),
        })
    }

    fn current(&self, a: &PersonalAssistant) -> bool {
        let id = format!("pe-{}", self.event);
        let Some(event) = a.events.iter().find(|e| e.id == id) else {
            return false;
        };
        if self.stopped.is_some() {
            return stopped(a, event);
        }
        untouched(a, event)
            && event.received_at == self.at
            && matches!(&event.source, EventSource::Human { text, .. } if text == &self.text)
    }
}

fn stopped(a: &PersonalAssistant, event: &PersonalEvent) -> bool {
    event.state == EventState::Failed && a.events.iter().any(|e|
        matches!(&e.source, EventSource::Internal { what } if what == &format!("reply-stop:{}", event.id)))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Body {
    Final(Snapshot),
    Line(Forward),
    Message(Signed),
    Check(Reconcile),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    body: Body,
    proof: Signed,
}

/// An immutable transfer for exactly one connection. A blocked stream must
/// reacquire the source privacy and membership guards on every subsequent
/// write, including FIN. No mutable assistant state escapes to the transport.
pub struct Prepared {
    bytes: Vec<u8>,
    expected: Value,
    pins: Route,
    binding: Key,
    revision: u64,
    folder: std::path::PathBuf,
    expires: Option<u64>,
    withdrawal_only: bool,
}

impl Prepared {
    /// A valid receipt for a different cursor on this stream is not success.
    pub fn confirm(
        &self,
        path: &Handoff,
        source: &Host,
        bytes: &[u8],
        channel: &mut Channel<'_>,
    ) -> Result<(), String> {
        if path.pins != self.pins
            || channel.binding != self.binding
            || source.store().folder() != self.folder
        {
            return Err("Wrong Alfred transfer receipt".into());
        }
        let proof = verify(&self.pins.home, &decode::<Signed>(bytes, MAX_PROOF)?)?;
        let mut expected = self.expected.clone();
        if self.withdrawal_only && proof["kind"] == RETIRED {
            expected["kind"] = json!(RETIRED);
        }
        if expected != proof {
            return Err("Receipt does not match the pending Alfred transfer".into());
        }
        if proof["kind"] == chat::RECEIVED {
            channel.authorize(Side::Source, &self.pins)?;
            return path.confirm_message(
                source,
                serde_json::from_value(proof["seal"].clone())
                    .map_err(|_| "Invalid Alfred message receipt")?,
            );
        }
        path.confirm_verified(
            source,
            proof,
            channel,
            self.withdrawal_only.then_some(self.revision),
        )
    }

    pub fn with_current<T>(
        &self,
        source: &Host,
        channel: &mut Channel<'_>,
        write: impl FnOnce(&[u8]) -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = crate::personal::authority_guard(source.store().folder());
        let doc = source.store().personal()?.ok_or("Missing Alfred")?;
        let a = doc
            .assistants
            .iter()
            .find(|a| a.id == self.pins.source_id)
            .ok_or("Missing Alfred")?;
        if self.folder != source.store().folder()
            || channel.binding != self.binding
            || self.revision != a.revision
            || !quiet(a)
        {
            return Err("Stale Alfred transfer".into());
        }
        if !self.withdrawal_only {
            check_source(a)?;
        }
        channel.authorize(Side::Source, &self.pins)?;
        let at = now();
        if at == 0 || self.expires.is_some_and(|end| at >= end) {
            return Err("Alfred memory expired during transfer".into());
        }
        write(&self.bytes)
    }
}

impl Body {
    fn ticket(&self) -> Result<(Key, Option<Cursor>), String> {
        match self {
            Self::Final(copy) => Ok((copy.manifest.digest, None)),
            Self::Line(line) => Ok((line.seal, Some(line.cursor()?))),
            Self::Message(note) => Ok((chat::digest(note), None)),
            Self::Check(check) => Ok((check.seal, None)),
        }
    }
}

fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Alfred handoff exceeds the transfer limit".into());
    }
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8], limit: usize) -> Result<T, String> {
    if bytes.len() > limit {
        return Err("Alfred handoff exceeds the transfer limit".into());
    }
    serde_json::from_slice(bytes).map_err(|_| "Malformed Alfred handoff".into())
}

fn inbox(a: &PersonalAssistant) -> Result<Vec<Forward>, String> {
    a.extra
        .get(INBOX)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map(|v| v.unwrap_or_default())
        .map_err(|_| "Unreadable Alfred inbox".into())
}

pub(super) fn quotes(a: &PersonalAssistant, index: &[Manifest]) -> Result<Vec<History>, String> {
    inbox(a)?
        .into_iter()
        .filter(|line| line.stopped.is_none())
        .map(|line| {
            let m = index
                .iter()
                .find(|m| m.digest == line.seal)
                .ok_or("Missing Alfred inbox source")?;
            let source = m
                .route
                .source
                .iter()
                .map(|n| format!("{n:02x}"))
                .collect::<String>();
            Ok(History::Quote {
                id: format!("{source}/event/pe-{}", line.event),
                at: line.at,
                text: line.text,
                role: "human".into(),
            })
        })
        .collect()
}

impl Handoff {
    /// Resolve routes from the protected home index, never from a peer.
    /// Permit outstanding withdrawals even after a privacy restriction.
    pub fn joined_sources(
        home: &Host,
        id: &str,
        roster: &mut Replica<'_>,
    ) -> Result<BTreeMap<Key, Self>, String> {
        let (alfred, endpoint) = roster.read_home()?;
        let (_, members) = roster.work_routes(now())?;
        let mut routes = BTreeMap::new();
        let _held = crate::personal::authority_guard(home.store().folder());
        let doc = home.store().personal()?.ok_or("Missing Alfred")?;
        let owner = doc
            .assistants
            .iter()
            .find(|a| a.id == id)
            .ok_or("Missing Alfred")?;
        let withdrawals = memory::withdrawals(owner)?;
        for manifest in imports(owner)? {
            memory::check_withdrawals(roster, &manifest, &withdrawals)?;
            let pins = manifest.route;
            if (pins.alfred, pins.home) != (alfred, endpoint) || pins.home_id != id {
                return Err("Wrong Alfred chat owner".into());
            }
            let Some(scope) = members
                .get(&pins.source)
                .filter(|s| s.agreement == pins.agreement)
            else {
                continue;
            };
            let peer = roster.work_endpoint(*scope, now())?;
            if routes.insert(peer, Self { pins }).is_some() {
                return Err("Ambiguous Alfred source".into());
            }
        }
        Ok(routes)
    }

    fn document(&self, kind: &str, binding: Key, seal: Key, line: Option<Cursor>) -> Value {
        json!({"domain": DOMAIN, "kind":kind, "route":self.pins,
               "binding":binding, "seal":seal, "line":line})
    }

    fn check_document(&self, kind: &str, binding: Key, check: &Reconcile) -> Value {
        let mut doc = self.document(kind, binding, check.seal, None);
        doc["withdrawn"] = json!(check.withdrawn);
        doc
    }

    fn send_document(&self, binding: Key, body: &Body) -> Result<Value, String> {
        let (seal, cursor) = body.ticket()?;
        let kind = if matches!(body, Body::Message(_)) {
            chat::TRANSFER
        } else {
            SEND
        };
        let mut doc = self.document(kind, binding, seal, cursor);
        if let Body::Line(Forward {
            stopped: Some(_),
            after,
            ..
        }) = body
        {
            doc["stoppedAfter"] = json!(after);
        }
        Ok(doc)
    }

    /// Ask what committed before retransmitting an uncertain seal. This also
    /// withdraws stale facts after joining. Only row numbers cross the link.
    pub fn prepare_reconcile(
        &self,
        source: &Host,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Prepared, String> {
        let queued_only = channel.queued_only;
        let current = |a: &PersonalAssistant| -> Result<Reconcile, String> {
            let state = state(a)?;
            if queued_only && !matches!(state, Some(State::Joined { .. })) {
                return Err("A queue cannot recover Alfred ownership".into());
            }
            let Some(
                State::Sealed(m)
                | State::Restricted { manifest: m, .. }
                | State::Joined { manifest: m, .. },
            ) = state
            else {
                return Err("Alfred has no sealed history".into());
            };
            if m.route != self.pins {
                return Err("Changed Alfred handoff".into());
            }
            let check = Reconcile::current(source, a, &m)?;
            if check.withdrawn.is_empty() {
                check_source(a)?;
                if m.allowed != a.privacy.allowed_endpoints {
                    return Err("Changed Alfred privacy".into());
                }
            }
            Ok(check)
        };
        channel.authorize(Side::Source, &self.pins)?;
        let observed = source.personal_get(&self.pins.source_id)?;
        let check = current(&observed)?;
        let doc = self.check_document(CHECK, channel.binding, &check);
        let proof = sign(&doc)?;
        if verify(&self.pins.source, &proof)? != doc {
            return Err("Wrong Alfred recovery signature".into());
        }
        source.change_assistant(&self.pins.source_id, |a| {
            if a.revision != observed.revision || current(a)? != check {
                return Err("Alfred memory changed during recovery".into());
            }
            channel.authorize(Side::Source, &self.pins)?;
            let withdrawal_only = !check.withdrawn.is_empty();
            let expected = self.check_document(COMMIT, channel.binding, &check);
            let bytes = encode(
                &Frame {
                    body: Body::Check(check),
                    proof,
                },
                MAX_PROOF,
            )?;
            Ok(Prepared {
                bytes,
                expected,
                pins: self.pins.clone(),
                binding: channel.binding,
                revision: a.revision,
                folder: source.store().folder().to_owned(),
                expires: None,
                withdrawal_only,
            })
        })
    }

    #[cfg(test)]
    pub(super) fn reconcile(
        &self,
        source: &Host,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Vec<u8>, String> {
        Ok(self.prepare_reconcile(source, channel, sign)?.bytes)
    }

    /// Return the durable turn even when recovering after a lost response.
    pub fn begin(&self, source: &Host, channel: &mut Channel<'_>) -> Result<u64, String> {
        channel.authorize(Side::Source, &self.pins)?;
        if channel.queued_only {
            return Err("A queue cannot start an Alfred handoff".into());
        }
        self.leave(source)
    }

    /// One authenticated stream performs exactly one action. Withdraw stale
    /// facts even if the person has since disabled sharing. Neither a failed
    /// check nor a retired seal falls through to sending content.
    pub fn prepare_next(
        &self,
        source: &Host,
        call_active: bool,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Option<Prepared>, String> {
        channel.authorize(Side::Source, &self.pins)?;
        let (urgent, turn) = source.change_assistant(&self.pins.source_id, |a| {
            let state = state(a)?;
            if channel.queued_only && !matches!(state, Some(State::Joined { .. })) {
                return Err("Expected a committed Alfred join".into());
            }
            let (m, acknowledged) = match state {
                Some(State::Sealed(m)) => (m, BTreeSet::new()),
                Some(State::Restricted {
                    manifest,
                    withdrawn,
                }) => {
                    // Changes to privacy never turn a previous removal receipt
                    // into ownership. Require a fresh check on restoration.
                    if manifest.route != self.pins {
                        return Err("Changed Alfred handoff".into());
                    }
                    if check_source(a).is_ok() && a.privacy.allowed_endpoints == manifest.allowed {
                        return Ok((true, None));
                    }
                    (manifest, withdrawn)
                }
                Some(State::Joined {
                    manifest,
                    withdrawn,
                    ..
                }) => (manifest, withdrawn),
                _ => return Ok((false, None)),
            };
            if m.route != self.pins {
                return Err("Changed Alfred handoff".into());
            }
            let urgent = Reconcile::pending(source, a, &m, &acknowledged)?.0;
            // An unreadable outbox must never hold up a memory withdrawal.
            if !urgent {
                self.discard_expired(a, now())?;
            }
            Ok((urgent, Some(m.turn)))
        })?;
        if urgent {
            return self.prepare_reconcile(source, channel, sign).map(Some);
        }
        let turn = if channel.queued_only {
            turn.ok_or("Missing Alfred join")?
        } else {
            self.begin(source, channel)?
        };
        self.prepare(source, turn, call_active, channel, sign)
    }

    /// Send the immutable final copy, then one outstanding chat line at a
    /// time. Reconnect with a fresh Channel and sign the same content again.
    pub fn prepare(
        &self,
        source: &Host,
        turn: u64,
        call_active: bool,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Option<Prepared>, String> {
        channel.authorize(Side::Source, &self.pins)?;
        let current = source.personal_get(&self.pins.source_id)?;
        let body = match state(&current)? {
            Some(State::Joined {
                ref manifest,
                pending,
                ..
            }) => {
                if manifest.turn != turn || manifest.route != self.pins {
                    return Err("Stale Alfred handoff".into());
                }
                if let Some(note) = self.next_message(&current, pending.is_some(), channel)? {
                    Body::Message(note)
                } else if let Some(line) = self.next_line(source, turn)? {
                    Body::Line(line)
                } else {
                    return Ok(None);
                }
            }
            _ if channel.queued_only => return Err("Alfred is no longer joined".into()),
            _ => Body::Final(self.seal(source, turn, call_active)?),
        };
        let (seal, cursor) = body.ticket()?;
        let doc = self.send_document(channel.binding, &body)?;
        let proof = sign(&doc)?;
        if verify(&self.pins.source, &proof)? != doc {
            return Err("Wrong Alfred source signature".into());
        }
        let mut packet = Frame { body, proof };
        let frame = encode(&packet, MAX_PACKET)?;
        // Signing can block. A local privacy edit, removal or earlier
        // delivery winning that race must prevent releasing stale bytes.
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            let message = matches!(packet.body, Body::Message(_));
            let (m, deadline) = match state(a)? {
                Some(State::Sealed(m)) if cursor.is_none() => (m, None),
                Some(State::Joined {
                    manifest,
                    pending,
                    withdrawn,
                    ..
                }) if (cursor.is_some() || message) && pending == cursor => {
                    let (urgent, deadline) = Reconcile::pending(source, a, &manifest, &withdrawn)?;
                    if urgent {
                        return Err("Withdraw changed Alfred memories before sending chat".into());
                    }
                    (manifest, deadline)
                }
                _ => return Err("Stale Alfred transfer".into()),
            };
            if (!message && m.digest != seal)
                || m.route != self.pins
                || m.allowed != a.privacy.allowed_endpoints
            {
                return Err("Changed Alfred handoff".into());
            }
            channel.authorize(Side::Source, &self.pins)?;
            if matches!(&packet.body, Body::Line(line) if !line.current(a)) {
                return Err("Queued Alfred message changed during signing".into());
            }
            let expires = if let Body::Message(note) = &packet.body {
                let until = self.recheck_message(a, note, channel)?;
                Some(until.min(deadline.unwrap_or(u64::MAX)))
            } else if let Body::Final(copy) = &mut packet.body {
                copy.require_current(a, now())?;
                copy.rows
                    .iter()
                    .filter_map(|row| match row {
                        History::Memory { expires, .. } => *expires,
                        _ => None,
                    })
                    .min()
            } else {
                deadline
            };
            Ok(Some(Prepared {
                bytes: frame,
                expected: self.document(
                    if message { chat::RECEIVED } else { COMMIT },
                    channel.binding,
                    seal,
                    cursor,
                ),
                pins: self.pins.clone(),
                binding: channel.binding,
                revision: a.revision,
                folder: source.store().folder().to_owned(),
                expires,
                withdrawal_only: false,
            }))
        })
    }

    // Fixture-only access to bytes for malformed-frame and replay tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn send(
        &self,
        source: &Host,
        turn: u64,
        call_active: bool,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .prepare(source, turn, call_active, channel, sign)?
            .map(|p| p.bytes))
    }

    /// The signing callback only sees a closed receipt after change_assistant
    /// has returned success. Lost signatures replay the same committed copy.
    pub fn receive(
        &self,
        home: &Host,
        bytes: &[u8],
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Vec<u8>, String> {
        channel.authorize(Side::Home, &self.pins)?;
        let Frame { body, proof } = decode(bytes, MAX_PACKET)?;
        if channel.queued_only && matches!(body, Body::Final(_)) {
            return Err("An Alfred queue cannot install history".into());
        }
        let (seal, cursor) = body.ticket()?;
        let expected = match &body {
            Body::Check(check) => self.check_document(CHECK, channel.binding, check),
            _ => self.send_document(channel.binding, &body)?,
        };
        if proof.payload.len() > MAX_PROOF
            || proof.signature.len() > 128
            || verify(&self.pins.source, &proof)? != expected
        {
            return Err("Wrong Alfred transfer proof".into());
        }
        channel.authorize(Side::Home, &self.pins)?;
        let mut doc = self.document(COMMIT, channel.binding, seal, cursor);
        match body {
            Body::Final(copy) => self.install(home, &copy)?,
            Body::Line(line) => self.store_line(home, line)?,
            Body::Message(note) => {
                self.store_message(home, note, channel)?;
                doc = self.document(chat::RECEIVED, channel.binding, seal, None);
            }
            Body::Check(check) => {
                let kind = if check.apply(home, self)? {
                    // Only committed copies have validated row positions.
                    // Local::linked persists this change before any receipt.
                    (channel.check)(Side::Home, &self.pins, channel.binding, None, Some(&check))?;
                    COMMIT
                } else {
                    RETIRED
                };
                doc = self.check_document(kind, channel.binding, &check);
            }
        }
        channel.authorize(Side::Home, &self.pins)?;
        let receipt = sign(&doc)?;
        if verify(&self.pins.home, &receipt)? != doc {
            return Err("Wrong Alfred home signature".into());
        }
        channel.authorize(Side::Home, &self.pins)?;
        encode(&receipt, MAX_PROOF)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn confirm(
        &self,
        source: &Host,
        bytes: &[u8],
        channel: &mut Channel<'_>,
    ) -> Result<(), String> {
        let proof = verify(&self.pins.home, &decode::<Signed>(bytes, MAX_PROOF)?)?;
        self.confirm_verified(source, proof, channel, None)
    }

    fn confirm_verified(
        &self,
        source: &Host,
        proof: Value,
        channel: &mut Channel<'_>,
        withdrawal_revision: Option<u64>,
    ) -> Result<(), String> {
        channel.authorize(Side::Source, &self.pins)?;
        source.change_assistant(&self.pins.source_id, |a| {
            let (manifest, delivered, pending, mut withdrawn, sealed) = match state(a)? {
                Some(State::Sealed(m)) => (m, None, None, BTreeSet::new(), true),
                Some(State::Restricted {
                    manifest,
                    withdrawn,
                }) if proof.get("withdrawn").is_some() => (manifest, None, None, withdrawn, true),
                Some(State::Joined {
                    manifest,
                    delivered,
                    pending,
                    withdrawn,
                }) => (manifest, delivered, pending, withdrawn, false),
                _ => return Err("Alfred is not sealed".into()),
            };
            if sealed && channel.queued_only {
                return Err("A queue cannot confirm Alfred ownership".into());
            }
            if manifest.route != self.pins {
                return Err("Changed Alfred handoff".into());
            }
            // Removing a fact while local-only cannot also grant ownership
            // if sharing is restored before the receipt arrives. Hold this
            // check and the state transition under the same source lock.
            if sealed && withdrawal_revision.is_some_and(|r| r != a.revision) {
                return Err("Recheck Alfred sharing before changing ownership".into());
            }
            let binding = channel.binding;
            let matches = |cursor| proof == self.document(COMMIT, binding, manifest.digest, cursor);
            let recovered = proof.get("withdrawn").is_some();
            let restricted =
                check_source(a).is_err() || a.privacy.allowed_endpoints != manifest.allowed;
            if restricted && !recovered {
                return Err("Changed Alfred handoff".into());
            }
            if sealed || recovered {
                let check = Reconcile::current(source, a, &manifest)?;
                if recovered {
                    if restricted && check.withdrawn.is_empty() {
                        return Err("Changed Alfred handoff".into());
                    }
                    let retired = sealed
                        && !check.withdrawn.is_empty()
                        && proof == self.check_document(RETIRED, channel.binding, &check);
                    if !retired && proof != self.check_document(COMMIT, channel.binding, &check) {
                        return Err("Stale Alfred recovery receipt".into());
                    }
                    // An exact removal can be recorded under stricter privacy.
                    // Do not advance ownership until a future authorized check.
                    if restricted && sealed {
                        channel.authorize(Side::Source, &self.pins)?;
                        return save(
                            a,
                            State::Restricted {
                                manifest,
                                withdrawn: check.withdrawn,
                            },
                        );
                    }
                    if retired {
                        // Home has durably barred this exact old seal. Permit
                        // a fresh snapshot, never restart local reasoning.
                        channel.authorize(Side::Source, &self.pins)?;
                        return save(
                            a,
                            State::Leaving {
                                route: self.pins.clone(),
                                turn: a.revision.checked_add(1).ok_or("Alfred turn exhausted")?,
                                until: 0,
                            },
                        );
                    }
                    withdrawn = check.withdrawn;
                } else if !check.withdrawn.is_empty() {
                    return Err("Reconcile Alfred memory before joining".into());
                }
            }
            channel.authorize(Side::Source, &self.pins)?;
            if recovered || matches(None) || delivered.is_some() && matches(delivered) {
                return save(
                    a,
                    State::Joined {
                        manifest,
                        delivered,
                        pending,
                        withdrawn,
                    },
                );
            }
            if pending.is_none() || !matches(pending) {
                return Err("Alfred receipt is for a different handoff".into());
            }
            save(
                a,
                State::Joined {
                    manifest,
                    delivered: pending,
                    pending: None,
                    withdrawn,
                },
            )
        })
    }

    fn next_line(&self, source: &Host, turn: u64) -> Result<Option<Forward>, String> {
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            let Some(State::Joined {
                manifest,
                delivered,
                pending,
                withdrawn,
            }) = state(a)?
            else {
                return Err("Missing Alfred handoff receipt".into());
            };
            if manifest.route != self.pins
                || manifest.turn != turn
                || manifest.allowed != a.privacy.allowed_endpoints
            {
                return Err("Changed Alfred handoff".into());
            }
            let after = delivered.map_or(manifest.through_event, |c| c.event);
            for e in &a.events {
                let EventSource::Human { text, .. } = &e.source else {
                    continue;
                };
                let event =
                    e.id.strip_prefix("pe-")
                        .and_then(|s| s.parse::<u64>().ok())
                        .ok_or("Invalid Alfred event")?;
                if event <= after {
                    continue;
                }
                // A stopped pending line may already have arrived. Preserve
                // its original cursor, never transmit its words again, and
                // require the home's receipt before advancing past it.
                if let Some(cursor) = pending.filter(|p| p.event == event && stopped(a, e)) {
                    return Ok(Some(Forward {
                        seal: manifest.digest,
                        after,
                        event,
                        at: 0,
                        text: String::new(),
                        stopped: Some(cursor.digest),
                    }));
                }
                if !untouched(a, e) {
                    continue;
                }
                let line = Forward {
                    seal: manifest.digest,
                    after,
                    event,
                    at: e.received_at,
                    text: text.clone(),
                    stopped: None,
                };
                let cursor = line.cursor()?;
                if event > a.counters.event || pending.is_some_and(|p| p != cursor) {
                    return Err("Queued Alfred message changed".into());
                }
                save(
                    a,
                    State::Joined {
                        manifest,
                        delivered,
                        pending: Some(cursor),
                        withdrawn,
                    },
                )?;
                return Ok(Some(line));
            }
            if pending.is_some() {
                return Err("Missing queued Alfred message".into());
            }
            Ok(None)
        })
    }

    fn store_line(&self, home: &Host, line: Forward) -> Result<(), String> {
        home.change_assistant(&self.pins.home_id, |a| {
            let index = self.home_index(a)?;
            let m = index
                .iter()
                .find(|m| m.route == self.pins && m.digest == line.seal)
                .ok_or("Missing committed Alfred copy")?;
            Archive::open(home)?.load(m)?;
            let mut lines = inbox(a)?;
            let mut after = m.through_event;
            for old in lines.iter().filter(|l| l.seal == line.seal) {
                if old == &line
                    || line.stopped.is_some()
                        && line.after == old.after
                        && line.cursor()? == old.cursor()?
                {
                    return Ok(());
                }
                after = old.event;
            }
            if line.after != after
                || line.event <= after
                || (line.stopped.is_none() && line.text.trim().is_empty())
                || line.text.len() > crate::personal::MAX_TEXT_BYTES
                || lines.len() >= 256
            {
                return Err("Invalid or out-of-order Alfred message, or inbox full".into());
            }
            lines.push(line);
            let bytes = encode(&lines, 1024 * 1024)?;
            a.extra.insert(
                INBOX.into(),
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            );
            Ok(())
        })
    }
}
