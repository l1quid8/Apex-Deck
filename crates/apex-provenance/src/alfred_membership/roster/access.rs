//! A read proof for one authenticated connection. Only the challenge and
//! response go on the wire. Drop the session on disconnect. Like link checks,
//! a refusal can retire an expired renewal, which the caller must persist.
use super::*;

const CHALLENGE_MS: u64 = 30_000;

/// Local transport evidence, including for the computer's own window.
/// Use the live peer identity and exporter, never packet or renderer fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    peer: Key,
    binding: Key,
}

impl Connection {
    pub fn from_transport(peer: Option<Key>, binding: Key) -> Result<Self, String> {
        let peer = peer.ok_or("An authenticated Alfred peer is required")?;
        if peer == [0; 32] || binding == [0; 32] {
            return Err("Missing Alfred connection identity".into());
        }
        Ok(Self { peer, binding })
    }
}

/// Closed list for the native caller. This proof cannot authorize a command,
/// a general Deck session, or delivery to a notification address.
pub enum Read {
    Chat,
    LiveText,
    Memory,
    Brief,
    Request,
    Step,
    File,
    Call,
    Browser,
    SearchHit,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadChallenge {
    head: Head,
    machine: Key,
    reader: Key,
    nonce: Key,
    issued: u64,
}

impl ReadChallenge {
    fn document(&self, binding: Key) -> Value {
        json!({"domain":DOMAIN, "kind":"alfred.read.v1", "challenge":self, "binding":binding})
    }

    fn fresh(&self, now: u64) -> bool {
        now.checked_sub(self.issued)
            .is_some_and(|age| age < CHALLENGE_MS)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadResponse {
    proof: Signed,
}

struct Guard {
    owner: Key,
    head: Head,
    connection: Connection,
    last_ms: u64,
    deadline: u64,
}

impl Guard {
    fn check(
        &mut self,
        replica: &mut Replica<'_>,
        connection: Connection,
        now: u64,
    ) -> Result<Key, String> {
        if self.owner != replica.state.owner
            || self.connection != connection
            || self.head != replica.head()
            || replica.current_until(now)?.is_none()
            || now < self.last_ms
            || now >= self.deadline
        {
            return Err("Alfred read session is no longer current".into());
        }
        self.last_ms = now;
        replica.reader_key(connection.peer)
    }
}

pub struct PendingRead {
    challenge: ReadChallenge,
    guard: Guard,
}

impl PendingRead {
    pub fn challenge(&self) -> &ReadChallenge {
        &self.challenge
    }
}

/// Held only by the machine releasing the data. Never serialized or cloned.
pub struct ReadSession(Option<Guard>);

impl Replica<'_> {
    /// The only archive this replica may serve. This identifies the scope,
    /// never authorizes reading it. Check the live session per item as well.
    pub fn read_home(&self) -> Result<([u8; 16], [u8; 32]), String> {
        if self.site != Site::Home {
            return Err("Only the Alfred home serves shared history".into());
        }
        Ok((self.roots.alfred, self.roots.home))
    }

    fn reader_key(&self, endpoint: Key) -> Result<Key, String> {
        if endpoint == self.roots.phone_endpoint {
            return Ok(self.roots.phone);
        }
        self.view()
            .members
            .values()
            .find(|m| m.device.endpoint == endpoint)
            .map(|m| m.device.service)
            .ok_or_else(|| "Unknown Alfred reader".into())
    }

    pub fn start_read(&mut self, connection: Connection, now: u64) -> Result<PendingRead, String> {
        let machine = match self.site {
            Site::Home => self.roots.home,
            Site::Computer(d) => d.endpoint,
            Site::Phone => return Err("Expected an Alfred machine".into()),
        };
        let deadline = self
            .current_until(now)?
            .ok_or("Waiting for current Alfred membership")?;
        self.reader_key(connection.peer)?;
        let mut nonce = [0; 32];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "Cannot start Alfred read")?;
        Ok(PendingRead {
            challenge: ReadChallenge {
                head: self.head(),
                machine,
                reader: connection.peer,
                nonce,
                issued: now,
            },
            guard: Guard {
                owner: self.state.owner,
                head: self.head(),
                connection,
                last_ms: now,
                deadline,
            },
        })
    }

    /// Only the native phone signer or a joined computer's service may answer.
    /// The requester independently checks the serving endpoint on its channel.
    pub fn answer_read(
        &mut self,
        connection: Connection,
        challenge: &ReadChallenge,
        key: &Ed25519KeyPair,
        now: u64,
    ) -> Result<ReadResponse, String> {
        let reader = match self.site {
            Site::Phone => self.roots.phone_endpoint,
            Site::Computer(d) => d.endpoint,
            Site::Home => return Err("The Alfred home is not a reader".into()),
        };
        if self.current_until(now)?.is_none()
            || !challenge.fresh(now)
            || challenge.head != self.head()
            || challenge.reader != reader
            || challenge.machine != connection.peer
            || !(connection.peer == self.roots.home
                || self
                    .view()
                    .members
                    .values()
                    .any(|m| m.device.endpoint == connection.peer))
        {
            return Err("Wrong or expired Alfred read challenge".into());
        }
        ensure_key(self.reader_key(reader)?, key)?;
        Ok(ReadResponse {
            proof: sign(key, &challenge.document(connection.binding))?,
        })
    }

    /// Every answer consumes the original, connection-local challenge.
    pub fn finish_read(
        &mut self,
        mut pending: PendingRead,
        connection: Connection,
        response: ReadResponse,
        now: u64,
    ) -> Result<ReadSession, String> {
        let signer = pending.guard.check(self, connection, now)?;
        if !pending.challenge.fresh(now) {
            return Err("Expired Alfred read challenge".into());
        }
        check(
            &signer,
            &response.proof,
            &pending.challenge.document(connection.binding),
        )?;
        Ok(ReadSession(Some(pending.guard)))
    }

    /// Check before each request and each outgoing item, including live text.
    /// A failed check closes this session even if a later renewal arrives.
    pub fn check_read(
        &mut self,
        session: &mut ReadSession,
        connection: Connection,
        _read: Read,
        now: u64,
    ) -> Result<(), String> {
        let mut guard = session.0.take().ok_or("Closed Alfred read session")?;
        guard.check(self, connection, now)?;
        session.0 = Some(guard);
        Ok(())
    }
}
