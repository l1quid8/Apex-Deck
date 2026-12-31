//! Only the staged native adapter holds a Channel. Never install plain
//! snapshots, acknowledge an uncommitted write, or dispatch a forwarded line.
use super::*;
use apex_provenance::{
    alfred_membership::roster::{Link, Replica},
    verify, Signed, DOMAIN,
};
use serde_json::{json, Value};

const MAX_PROOF: usize = 16 * 1024;
const SEND: &str = "alfred.handoff.send.v1";
const COMMIT: &str = "alfred.handoff.committed.v1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Source,
    Home,
}

type Check<'a> = dyn FnMut(Side, &Route, Key) -> Result<(), String> + 'a;

/// Use inside the current roster transaction. Obtain peer and binding from
/// the same live connection as the Link. Do not send until the journal saves.
pub struct Channel<'a> {
    binding: Key,
    check: Box<Check<'a>>,
}

impl<'a> Channel<'a> {
    pub fn linked(roster: &'a mut Replica<'_>, link: &'a Link, peer: Key, binding: Key) -> Self {
        Self::linked_at(roster, link, peer, binding, now)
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
            check: Box::new(move |side, pins, exporter| {
                let scope =
                    roster.check_work_link(link, peer, exporter, side == Side::Home, clock())?;
                if scope.alfred != pins.alfred
                    || scope.agreement != pins.agreement
                    || scope.machine != pins.source
                    || scope.home != pins.home
                {
                    return Err("Wrong Alfred handoff agreement".into());
                }
                Ok(())
            }),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture(
        binding: Key,
        check: impl FnMut(Side, &Route, Key) -> Result<(), String> + 'a,
    ) -> Self {
        Self {
            binding,
            check: Box::new(check),
        }
    }

    fn authorize(&mut self, side: Side, pins: &Route) -> Result<(), String> {
        if self.binding == [0; 32] {
            return Err("Missing Alfred channel binding".into());
        }
        (self.check)(side, pins, self.binding)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    event: u64,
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
}

impl Forward {
    fn cursor(&self) -> Result<Cursor, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Ok(Cursor {
            event: self.event,
            digest: Sha256::digest(bytes).into(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Body {
    Final(Snapshot),
    Line(Forward),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    body: Body,
    proof: Signed,
}

impl Body {
    fn ticket(&self) -> Result<(Key, Option<Cursor>), String> {
        match self {
            Self::Final(copy) => Ok((copy.manifest.digest, None)),
            Self::Line(line) => Ok((line.seal, Some(line.cursor()?))),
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
    fn document(&self, kind: &str, binding: Key, seal: Key, line: Option<Cursor>) -> Value {
        json!({"domain": DOMAIN, "kind":kind, "route":self.pins,
               "binding":binding, "seal":seal, "line":line})
    }

    /// Return the durable turn even when recovering after a lost response.
    pub fn begin(&self, source: &Host, channel: &mut Channel<'_>) -> Result<u64, String> {
        channel.authorize(Side::Source, &self.pins)?;
        self.leave(source)
    }

    /// Send the immutable final copy, then one outstanding chat line at a
    /// time. Reconnect with a fresh Channel and sign the same content again.
    pub fn send(
        &self,
        source: &Host,
        turn: u64,
        call_active: bool,
        channel: &mut Channel<'_>,
        sign: impl FnOnce(&Value) -> Result<Signed, String>,
    ) -> Result<Option<Vec<u8>>, String> {
        channel.authorize(Side::Source, &self.pins)?;
        let body = match state(&source.personal_get(&self.pins.source_id)?)? {
            Some(State::Joined { .. }) => match self.next_line(source, turn)? {
                Some(line) => Body::Line(line),
                None => return Ok(None),
            },
            _ => Body::Final(self.seal(source, turn, call_active)?),
        };
        let (seal, cursor) = body.ticket()?;
        let doc = self.document(SEND, channel.binding, seal, cursor);
        let proof = sign(&doc)?;
        if verify(&self.pins.source, &proof)? != doc {
            return Err("Wrong Alfred source signature".into());
        }
        let frame = encode(&Frame { body, proof }, MAX_BYTES + MAX_PROOF)?;
        // Signing can block. A local privacy edit, removal or earlier
        // delivery winning that race must prevent releasing stale bytes.
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            let m = match state(a)? {
                Some(State::Sealed(m)) if cursor.is_none() => m,
                Some(State::Joined {
                    manifest, pending, ..
                }) if cursor.is_some() && pending == cursor => manifest,
                _ => return Err("Stale Alfred transfer".into()),
            };
            if m.digest != seal || m.route != self.pins || m.allowed != a.privacy.allowed_endpoints
            {
                return Err("Changed Alfred handoff".into());
            }
            channel.authorize(Side::Source, &self.pins)?;
            Ok(Some(frame))
        })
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
        let Frame { body, proof } = decode(bytes, MAX_BYTES + MAX_PROOF)?;
        let (seal, cursor) = body.ticket()?;
        if proof.payload.len() > MAX_PROOF
            || proof.signature.len() > 128
            || verify(&self.pins.source, &proof)?
                != self.document(SEND, channel.binding, seal, cursor)
        {
            return Err("Wrong Alfred transfer proof".into());
        }
        channel.authorize(Side::Home, &self.pins)?;
        match body {
            Body::Final(copy) => self.install(home, &copy)?,
            Body::Line(line) => self.store_line(home, line)?,
        }
        channel.authorize(Side::Home, &self.pins)?;
        let doc = self.document(COMMIT, channel.binding, seal, cursor);
        let receipt = sign(&doc)?;
        if verify(&self.pins.home, &receipt)? != doc {
            return Err("Wrong Alfred home signature".into());
        }
        encode(&receipt, MAX_PROOF)
    }

    pub fn confirm(
        &self,
        source: &Host,
        bytes: &[u8],
        channel: &mut Channel<'_>,
    ) -> Result<(), String> {
        channel.authorize(Side::Source, &self.pins)?;
        let proof = verify(&self.pins.home, &decode::<Signed>(bytes, MAX_PROOF)?)?;
        source.change_assistant(&self.pins.source_id, |a| {
            check_source(a)?;
            let (manifest, delivered, pending) = match state(a)? {
                Some(State::Sealed(m)) => (m, None, None),
                Some(State::Joined {
                    manifest,
                    delivered,
                    pending,
                }) => (manifest, delivered, pending),
                _ => return Err("Alfred is not sealed".into()),
            };
            if manifest.route != self.pins || a.privacy.allowed_endpoints != manifest.allowed {
                return Err("Changed Alfred handoff".into());
            }
            let matches =
                |cursor| proof == self.document(COMMIT, channel.binding, manifest.digest, cursor);
            if matches(None) || delivered.is_some() && matches(delivered) {
                return save(
                    a,
                    State::Joined {
                        manifest,
                        delivered,
                        pending,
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
                if event <= after || !untouched(a, e) {
                    continue;
                }
                let line = Forward {
                    seal: manifest.digest,
                    after,
                    event,
                    at: e.received_at,
                    text: text.clone(),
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
                if old == &line {
                    return Ok(());
                }
                after = old.event;
            }
            if line.after != after
                || line.event <= after
                || line.text.trim().is_empty()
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
