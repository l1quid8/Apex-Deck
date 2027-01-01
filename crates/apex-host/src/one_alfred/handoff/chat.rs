//! A new Send is independent of the transfer envelope. A history line, a
//! decision and a transport signature can never enter this queue as requests.
use super::*;
use apex_provenance::{
    alfred_membership::roster::{work::Scope, Head, Replica},
    verify, Signed, DOMAIN,
};
use serde_json::Value;

mod catchup;
pub(super) use catchup::ChatSelection;
pub use catchup::{catchup_page, MAX_CATCHUP_EXCHANGES};
mod reply;
pub(in crate::one_alfred) mod status_request;
pub use reply::{HomeChat, ReplyProvider, ReplyStep};

pub(super) const OUTBOX: &str = "alfredOutgoingV1";
pub(super) const CHAT: &str = "alfredChatV1";
pub(super) const TRANSFER: &str = "alfred.chat.transfer.v1";
pub(super) const RECEIVED: &str = "alfred.chat.received.v1";
const SEND: &str = "alfred.chat.send.v1";
const WEEK: u64 = 7 * 86_400_000;
const SKEW: u64 = 300_000;
const MAX_ENTRIES: usize = 64;
const MAX_NOTE: usize = 16 * 1024;
type Id = [u8; 16];

/// Names one exact signed Send across retries. This native-only reference
/// carries no words and grants no access to the conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MessageRef(Key);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    domain: String,
    kind: String,
    button: String,
    route: Route,
    seal: Key,
    head: Head,
    id: Id,
    issued: u64,
    expires: u64,
    thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<status_request::ThreadTarget>,
    text: String,
}

impl Message {
    fn open(sender: &Key, proof: &Signed) -> Result<Self, String> {
        if proof.payload.len() > MAX_NOTE || proof.signature.len() > 128 {
            return Err("Oversized Alfred message".into());
        }
        verify(sender, proof)?;
        let note: Self =
            serde_json::from_str(&proof.payload).map_err(|_| "Malformed Alfred message")?;
        if note.domain != DOMAIN
            || !((note.kind == SEND && note.button == "Send" && note.start.is_none())
                || (note.is_work() && proof.payload.len() <= 4096))
            || note.route.source != *sender
            || note.id == [0; 16]
            || note.issued == 0
            || note.issued.checked_add(WEEK) != Some(note.expires)
            || note.text.trim().is_empty()
            || note
                .text
                .lines()
                .any(|line| line.starts_with("Attached image: "))
            || note
                .thread
                .as_ref()
                .is_some_and(|t| t.trim().is_empty() || t.len() > 1024)
        {
            return Err("Invalid Alfred Send action".into());
        }
        Ok(note)
    }

    fn scope(&self) -> Scope {
        Scope {
            alfred: self.route.alfred,
            home: self.route.home,
            machine: self.route.source,
            agreement: self.route.agreement,
        }
    }

    fn live(&self, at: u64) -> Result<(), String> {
        if at == 0 || self.issued > at.saturating_add(SKEW) || at >= self.expires {
            return Err("Alfred message is outside its delivery window".into());
        }
        Ok(())
    }

    fn source(&self, a: &PersonalAssistant, path: &Handoff) -> Result<(), String> {
        if self.route != path.pins
            || joined_route(a)? != self.route
            || !matches!(state(a)?, Some(State::Joined {manifest, ..}) if manifest.digest == self.seal)
        {
            return Err("Changed Alfred message source".into());
        }
        Ok(())
    }

    fn manifest<'a>(&self, index: &'a [Manifest]) -> Result<&'a Manifest, String> {
        index
            .iter()
            .find(|m| m.route == self.route && m.digest == self.seal)
            .ok_or_else(|| "Uncommitted Alfred message source".into())
    }
}

// The outer transfer and receipt bind the exact service-signed payload.
// Verification is separate on both ends, including on every restart.
pub(super) fn digest(proof: &Signed) -> Key {
    Sha256::digest(proof.payload.as_bytes()).into()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Outgoing {
    id: Id,
    digest: Key,
    // A missing payload counts as received only without a discard marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discarded: Option<Discarded>,
    pending: Option<Signed>,
}

#[derive(Serialize, Deserialize)]
enum Discarded {
    Expired,
    Removed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    sender: Key,
    note: Signed,
    // The ticket commits to the selected computer, agreement, operation
    // and signed request. A queue restore must not redo target selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket: Option<Key>,
    // A home reset is a local boundary, independent of the sender's clock.
    in_context: bool,
    // Written atomically with the charge or a known unsent outcome.
    // An Unknown synthesized from a restored claim is insufficient.
    #[serde(default)]
    accounted: bool,
    reply: Reply,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Reply {
    Waiting,
    // Earlier trial claims stored no cost metadata.
    Started,
    Dispatching {
        endpoint: String,
        bytes: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<crate::personal::CostEntry>,
    },
    Answer {
        at: u64,
        text: String,
        #[serde(default)]
        memory: Option<Key>,
    },
    Unknown {
        at: u64,
    },
}

fn load<T: serde::de::DeserializeOwned>(
    a: &PersonalAssistant,
    key: &str,
) -> Result<Vec<T>, String> {
    let Some(saved) = a.extra.get(key) else {
        return Ok(vec![]);
    };
    let rows: Vec<T> =
        serde_json::from_value(saved.clone()).map_err(|_| "Unreadable Alfred chat")?;
    if rows.len() > MAX_ENTRIES {
        return Err("Invalid Alfred chat size".into());
    }
    Ok(rows)
}

fn store<T: Serialize>(a: &mut PersonalAssistant, key: &str, rows: &[T]) -> Result<(), String> {
    if rows.len() > MAX_ENTRIES {
        return Err("Alfred chat is full".into());
    }
    a.extra.insert(
        key.into(),
        serde_json::to_value(rows).map_err(|e| e.to_string())?,
    );
    Ok(())
}

fn matches_request(old: Key, proof: &Signed) -> Result<(), String> {
    if old == digest(proof) {
        Ok(())
    } else {
        Err("Conflicting Alfred message ID".into())
    }
}

impl Handoff {
    /// Called in a new transaction after the local Off has committed.
    /// No network, working key or current privacy grant is required. Keep
    /// ownership fenced even after a lost receipt. Leave local history alone.
    pub fn retire_outbox(&self, source: &Host, computer: &Replica<'_>) -> Result<usize, String> {
        let scope = computer
            .retired_work()
            .ok_or("Expected a retired Alfred agreement")?;
        if scope.machine != self.pins.source
            || scope.agreement != self.pins.agreement
            || scope.home != self.pins.home
            || scope.alfred != self.pins.alfred
        {
            return Err("Wrong retired Alfred agreement".into());
        }
        source.change_assistant(&self.pins.source_id, |a| {
            if !matches!(state(a)?, Some(State::Joined {manifest,..}) if manifest.route == self.pins) {
                return Err("Wrong retired Alfred conversation".into());
            }
            let mut rows = load::<Outgoing>(a, OUTBOX)?;
            let mut erased = 0;
            for row in &mut rows {
                if row.pending.take().is_some() {
                    row.discarded = Some(Discarded::Removed);
                    erased += 1;
                }
            }
            if erased > 0 {
                store(a, OUTBOX, &rows)?;
            }
            Ok(erased)
        })
    }

    pub(super) fn discard_expired(&self, a: &mut PersonalAssistant, at: u64) -> Result<(), String> {
        let mut rows = load::<Outgoing>(a, OUTBOX)?;
        let mut changed = false;
        for row in &mut rows {
            let Some(proof) = &row.pending else { continue };
            let note = Message::open(&self.pins.source, proof)?;
            if note.route != self.pins
                || note.id != row.id
                || digest(proof) != row.digest
                || row.discarded.is_some()
            {
                return Err("Changed queued Alfred message".into());
            }
            if at >= note.expires {
                row.pending = None;
                row.discarded = Some(Discarded::Expired);
                changed = true;
            }
        }
        if changed {
            store(a, OUTBOX, &rows)?;
        }
        Ok(())
    }

    /// Called only by native code with the already signed button and words.
    /// The source can be offline. It still needs a current local membership.
    pub fn queue_message(
        &self,
        source: &Host,
        roster: &mut Replica<'_>,
        proof: Signed,
    ) -> Result<MessageRef, String> {
        let note = Message::open(&self.pins.source, &proof)?;
        let message = MessageRef(digest(&proof));
        source.change_assistant(&self.pins.source_id, |a| {
            note.source(a, self)?;
            let at = now();
            note.live(at)?;
            roster.check_message_origin(note.scope(), note.head, false, at)?;
            let mut rows = load::<Outgoing>(a, OUTBOX)?;
            if let Some(old) = rows.iter().find(|r| r.id == note.id) {
                matches_request(old.digest, &proof)?;
                return Ok(message);
            }
            rows.push(Outgoing {
                id: note.id,
                digest: message.0,
                discarded: None,
                pending: Some(proof),
            });
            store(a, OUTBOX, &rows)?;
            Ok(message)
        })
    }

    pub(super) fn next_message(
        &self,
        a: &PersonalAssistant,
        quote_pending: bool,
        channel: &mut Channel<'_>,
    ) -> Result<Option<Signed>, String> {
        if quote_pending {
            return Ok(None);
        }
        for row in load::<Outgoing>(a, OUTBOX)? {
            let Some(proof) = row.pending else { continue };
            let note = Message::open(&self.pins.source, &proof)?;
            matches_request(row.digest, &proof)?;
            if note.id != row.id {
                return Err("Changed Alfred message ID".into());
            }
            let at = now();
            if at >= note.expires {
                continue;
            }
            note.source(a, self)?;
            note.live(at)?;
            channel.check_origin(Side::Source, &self.pins, Some(note.head))?;
            return Ok(Some(proof));
        }
        Ok(None)
    }

    pub(super) fn recheck_message(
        &self,
        a: &PersonalAssistant,
        signed: &Signed,
        channel: &mut Channel<'_>,
    ) -> Result<u64, String> {
        let next = self
            .next_message(a, false, channel)?
            .ok_or("Missing queued Alfred message")?;
        matches_request(digest(&next), signed)?;
        Ok(Message::open(&self.pins.source, &next)?.expires)
    }

    pub(super) fn confirm_message(&self, source: &Host, received: Key) -> Result<(), String> {
        source.change_assistant(&self.pins.source_id, |a| {
            if joined_route(a)? != self.pins {
                return Err("Changed Alfred message route".into());
            }
            let mut rows = load::<Outgoing>(a, OUTBOX)?;
            let row = rows
                .iter_mut()
                .find(|r| r.digest == received)
                .ok_or("Unknown Alfred message receipt")?;
            row.pending = None;
            row.discarded = None;
            store(a, OUTBOX, &rows)
        })
    }

    pub(super) fn store_message(
        &self,
        home: &Host,
        proof: Signed,
        channel: &mut Channel<'_>,
    ) -> Result<(), String> {
        let note = Message::open(&self.pins.source, &proof)?;
        if note.route != self.pins {
            return Err("Wrong Alfred message route".into());
        }
        home.change_assistant(&self.pins.home_id, |a| {
            let index = self.home_index(a)?;
            Archive::open(home)?.load(note.manifest(&index)?)?;
            let mut rows = load::<Entry>(a, CHAT)?;
            let mut prior = None;
            for row in rows.iter().filter(|r| r.sender == self.pins.source) {
                if Message::open(&row.sender, &row.note)?.id == note.id {
                    prior = Some(digest(&row.note));
                    break;
                }
            }
            channel.check_origin(Side::Home, &self.pins, Some(note.head))?;
            note.live(now())?;
            // A retry of a committed message must never spend again or
            // require a second spending decision to recover its receipt.
            if let Some(old) = prior {
                return matches_request(old, &proof);
            }
            if note.kind == SEND {
                reply::allowed(home, a, &note, now())?;
            } else {
                status_request::available(a)?;
            }
            rows.push(Entry {
                sender: self.pins.source,
                note: proof,
                ticket: None,
                in_context: true,
                accounted: false,
                reply: Reply::Waiting,
            });
            store(a, CHAT, &rows)
        })
    }

    /// Fixture only. There is no production signer until native Send has a
    /// trusted display and gesture. No transfer code can create this note.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_message(&self, source: &Host, head: Head, text: &str) -> Result<Value, String> {
        self.unsigned_message(source, head, text)
    }

    fn unsigned_message(&self, source: &Host, head: Head, text: &str) -> Result<Value, String> {
        use ring::rand::{SecureRandom, SystemRandom};
        let a = source.personal_get(&self.pins.source_id)?;
        let Some(State::Joined { manifest, .. }) = state(&a)? else {
            return Err("Alfred has not joined this home".into());
        };
        let mut id = [0; 16];
        SystemRandom::new()
            .fill(&mut id)
            .map_err(|_| "No Alfred message ID")?;
        let issued = now();
        serde_json::to_value(Message {
            domain: DOMAIN.into(),
            kind: SEND.into(),
            button: "Send".into(),
            route: self.pins.clone(),
            seal: manifest.digest,
            head,
            id,
            issued,
            expires: issued + WEEK,
            thread: None,
            start: None,
            text: text.into(),
        })
        .map_err(|e| e.to_string())
    }
}

pub(crate) fn new_conversation(a: &mut PersonalAssistant) -> Result<(), String> {
    if !a.extra.contains_key(CHAT) {
        return Ok(());
    }
    let mut rows = load::<Entry>(a, CHAT)?;
    for row in &mut rows {
        row.in_context = false;
    }
    store(a, CHAT, &rows)
}

pub(crate) fn answering(a: &PersonalAssistant) -> bool {
    a.extra.get(CHAT).is_some_and(|v| {
        v.as_array().is_none_or(|rows| {
            rows.iter()
                .any(|row| row["reply"] == "Started" || row["reply"].get("Dispatching").is_some())
        })
    })
}

pub(super) fn quotes(
    a: &PersonalAssistant,
    index: &[Manifest],
    exact: Option<MessageRef>,
    terminal_only: bool,
) -> Result<Vec<History>, String> {
    let mut lines = Vec::new();
    for row in load::<Entry>(a, CHAT)? {
        let note = Message::open(&row.sender, &row.note)?;
        note.manifest(index)?;
        if terminal_only && !matches!(row.reply, Reply::Answer { .. } | Reply::Unknown { .. }) {
            continue;
        }
        let hash = Sha256::digest(row.note.payload.as_bytes());
        if let Some(wanted) = exact {
            if hash[..] != wanted.0 {
                continue;
            }
            if !matches!(row.reply, Reply::Answer { .. }) {
                return Err("Alfred has no confirmed reply for this message".into());
            }
        }
        let id = format!("chat/{hash:x}");
        lines.push(History::Quote {
            id: format!("{id}-1"),
            at: note.issued,
            role: "human".into(),
            text: note.text,
        });
        let (at, role, text) = match row.reply {
            Reply::Waiting | Reply::Started | Reply::Dispatching { .. } => continue,
            Reply::Answer { at, text, .. } => (at, "assistant", text),
            Reply::Unknown { at } => (
                at,
                "system",
                "I couldn't confirm this reply. I won't try again automatically.".into(),
            ),
        };
        lines.push(History::Quote {
            id: format!("{id}-2"),
            at: at.max(note.issued),
            role: role.into(),
            text,
        });
    }
    if exact.is_some() && lines.len() != 2 {
        return Err("Missing or ambiguous Alfred exchange".into());
    }
    Ok(lines)
}

// Both startup and the home worker hold the reply lease. A crash anywhere
// past the durable claim must never turn the question back into waiting work.
pub(crate) fn recover(a: &mut PersonalAssistant) -> Result<(), String> {
    use crate::personal_worker::{cost_entry, ReasonOut};
    if answering(a) {
        let mut rows = load::<Entry>(a, CHAT)?;
        for row in &mut rows {
            let at = now();
            let unknown = |host, bytes| cost_entry("reply", &ReasonOut::default(), bytes, host, at);
            match &row.reply {
                Reply::Dispatching {
                    endpoint,
                    bytes,
                    cost,
                } => {
                    row.accounted = cost.is_some();
                    a.add_cost(
                        cost.clone()
                            .unwrap_or_else(|| unknown(endpoint.clone(), *bytes)),
                    );
                }
                Reply::Started => {
                    if let Ok(note) = Message::open(&row.sender, &row.note) {
                        a.add_cost(unknown(note.route.model.to_ascii_lowercase(), 0));
                    }
                }
                _ => continue,
            }
            row.reply = Reply::Unknown { at };
        }
        store(a, CHAT, &rows)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_provenance::{alfred_membership::roster::signing_identity, new_key, sign};

    #[tokio::test]
    async fn an_expired_tail_loses_its_words_but_does_not_get_a_delivery_receipt() {
        let (host, root, id) = crate::personal::tests::delivery_machine("expired-outbox");
        let mut a = host.personal_get(&id).unwrap();
        let service = new_key().unwrap();
        let path = Handoff::new(
            [1; 16],
            [2; 16],
            signing_identity(&service),
            [3; 32],
            id,
            "home".into(),
            "api.openai.com".into(),
        )
        .unwrap();
        let row = |n: u8, issued: u64| {
            let message = Message {
                domain: DOMAIN.into(),
                kind: SEND.into(),
                button: "Send".into(),
                route: path.pins.clone(),
                seal: [4; 32],
                head: Head {
                    revision: 1,
                    digest: [5; 32],
                },
                id: [n; 16],
                issued,
                expires: issued + WEEK,
                thread: None,
                start: None,
                text: format!("queued-{n}"),
            };
            let proof = sign(&service, &serde_json::to_value(&message).unwrap()).unwrap();
            Outgoing {
                id: message.id,
                digest: digest(&proof),
                pending: Some(proof),
                discarded: None,
            }
        };
        let queue = [row(1, 11), row(2, 10)];
        store(&mut a, OUTBOX, &queue).unwrap();
        let original = a.extra[OUTBOX].clone();
        path.discard_expired(&mut a, WEEK + 9).unwrap();
        assert_eq!(a.extra[OUTBOX], original);
        path.discard_expired(&mut a, WEEK + 10).unwrap();
        assert_eq!(a.extra[OUTBOX][0], original[0]);
        let saved = &a.extra[OUTBOX][1];
        assert_eq!(saved["digest"], original[1]["digest"]);
        assert_eq!(saved["discarded"], "Expired");
        assert!(saved["pending"].is_null());
        path.discard_expired(&mut a, WEEK + 9).unwrap();
        assert!(!a.extra[OUTBOX].to_string().contains("queued-2"));
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }
}
