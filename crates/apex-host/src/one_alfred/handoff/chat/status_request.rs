//! Distinct, signed native actions. Ordinary Send text, a thread
//! reference, archived quotes and model output never become work.
use super::*;

const KIND: &str = "alfred.chat.thread-status.v1";
const BUTTON: &str = "Check status";
const QUESTION: &str = "Is this thread working?";

const START: &str = "alfred.chat.start-thread.v1";

/// Signed by the source. The target derives the commitment from its own
/// folder and saved worker profiles. No remote paths or profiles are accepted.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadTarget {
    pub(in crate::one_alfred) scope: Scope,
    pub(in crate::one_alfred) workspace: String,
    pub(in crate::one_alfred) workers: Vec<String>,
    pub(in crate::one_alfred) selection: Key,
}

impl Message {
    pub(super) fn is_work(&self) -> bool {
        match &self.start {
            None => self.is_status(),
            Some(target) => {
                self.kind == START
                    && self.button == "Start thread"
                    && self.thread.is_none()
                    && target.scope.home == self.route.home
                    && target.scope.alfred == self.route.alfred
                    && (1..=160).contains(&target.workspace.len())
                    && (1..=10).contains(&target.workers.len())
                    && target.workers.iter().collect::<BTreeSet<_>>().len() == target.workers.len()
                    && target.workers.iter().all(|id| {
                        (1..=160).contains(&id.len()) && !id.chars().any(char::is_control)
                    })
            }
        }
    }

    pub(super) fn is_status(&self) -> bool {
        self.kind == KIND && self.button == BUTTON && self.text == QUESTION && self.thread.is_some()
    }
}

impl Handoff {
    /// Prepare the exact unsigned document for native review. This does
    /// not sign, enqueue or authorize work. The installed signer stays off.
    pub fn start_thread_document(
        &self,
        source: &Host,
        head: Head,
        target: ThreadTarget,
        text: &str,
    ) -> Result<Value, String> {
        let mut note = self.unsigned_message(source, head, text)?;
        note["kind"] = START.into();
        note["button"] = "Start thread".into();
        note["start"] = serde_json::to_value(target).map_err(|e| e.to_string())?;
        Ok(note)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_status(&self, source: &Host, head: Head, thread: &str) -> Result<Value, String> {
        let mut note = self.fixture_message(source, head, QUESTION)?;
        note["kind"] = KIND.into();
        note["button"] = BUTTON.into();
        note["thread"] = thread.into();
        Ok(note)
    }
}

pub(super) fn available(a: &PersonalAssistant) -> Result<(), String> {
    check_source(a)?;
    check_privacy(a)?;
    if a.paused || quiet(a) {
        return Err("Alfred cannot check this thread right now".into());
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::one_alfred) struct Intent {
    sender: Key,
    note: Signed,
}

#[derive(Clone)]
pub(in crate::one_alfred) struct Verified {
    pub digest: Key,
    pub origin: Scope,
    pub head: Head,
    pub issued: u64,
    pub thread: String,
    pub home_id: String,
    pub start: Option<(ThreadTarget, String)>,
}

impl Intent {
    pub(in crate::one_alfred) fn verify(&self) -> Result<Verified, String> {
        let note = Message::open(&self.sender, &self.note)?;
        if !note.is_work() {
            return Err("Expected a signed Alfred work request".into());
        }
        Ok(Verified {
            digest: digest(&self.note),
            origin: note.scope(),
            head: note.head,
            issued: note.issued,
            thread: match note.thread {
                Some(id) => id,
                None => format!("alfred-{:x}", Sha256::digest(self.note.payload.as_bytes())),
            },
            start: note.start.map(|target| (target, note.text)),
            home_id: note.route.home_id,
        })
    }
}

impl Verified {
    // Caller holds the same folder lock as conversation reset. Do not
    // recurse into change_assistant or release a grant for a later write.
    pub(in crate::one_alfred) fn check_waiting(
        &self,
        host: &Host,
        ticket: Option<Key>,
        settling: bool,
    ) -> Result<(), String> {
        let doc = host.store().personal()?.ok_or("Missing Alfred")?;
        let a = doc
            .assistants
            .iter()
            .find(|a| a.id == self.home_id)
            .ok_or("Missing Alfred")?;
        available(a)?;
        let rows = load::<Entry>(a, CHAT)?;
        let row = rows
            .iter()
            .find(|row| {
                (row.in_context || (settling && self.start.is_some() && ticket.is_some()))
                    && row.ticket == ticket
                    && matches!(row.reply, Reply::Waiting)
                    && row.sender == self.origin.machine
                    && digest(&row.note) == self.digest
            })
            .ok_or("Alfred status request is no longer pending")?;
        let note = Message::open(&row.sender, &row.note)?;
        note.manifest(&imports(a)?)?;
        Ok(())
    }
}

pub(in crate::one_alfred) enum Resolution {
    Answer(&'static str),
    Thread(String),
    Unknown,
}

/// Called under the home assistant transaction. Only terminal outcomes
/// from the durable queue may answer. A crash before the chat save leaves
/// the exact request available for reconciliation, never a new request ID.
pub(in crate::one_alfred) fn reconcile(
    a: &mut PersonalAssistant,
    mut advance: impl FnMut(
        Intent,
        Verified,
        bool,
        &mut Option<Key>,
        &[Scope],
    ) -> Result<Option<Resolution>, String>,
) -> Result<(), String> {
    available(a)?;
    let index = imports(a)?;
    let sources: Vec<_> = index
        .iter()
        .filter(|m| m.route.home_id == a.id)
        .map(|m| Scope {
            machine: m.route.source,
            agreement: m.route.agreement,
            home: m.route.home,
            alfred: m.route.alfred,
        })
        .collect();
    let mut rows = load::<Entry>(a, CHAT)?;
    let mut changed = false;
    for row in &mut rows {
        if !matches!(row.reply, Reply::Waiting) {
            continue;
        }
        let note = Message::open(&row.sender, &row.note)?;
        if !note.is_work() {
            continue;
        }
        if note.route.home_id != a.id {
            return Err("Wrong Alfred status conversation".into());
        }
        note.manifest(&index)?;
        let intent = Intent {
            sender: row.sender,
            note: row.note.clone(),
        };
        let verified = intent.verify()?;
        let before = row.ticket;
        let result = advance(intent, verified, row.in_context, &mut row.ticket, &sources)?;
        changed |= before != row.ticket;
        row.reply = match result {
            None => continue,
            Some(Resolution::Answer(message)) => Reply::Answer {
                at: now(),
                text: message.into(),
                // A point-in-time read must never become model context.
                memory: None,
            },
            Some(Resolution::Thread(text)) => Reply::Answer {
                at: now(),
                text,
                memory: None,
            },
            Some(Resolution::Unknown) => Reply::Unknown { at: now() },
        };
        changed = true;
    }
    if changed {
        store(a, CHAT, &rows)?;
    }
    Ok(())
}
