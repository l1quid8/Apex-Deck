//! A transport is evidence of a route, never of a human decision. Home and
//! computer supply their own authenticated peer and TLS exporter. No renderer
//! or packet may supply these inputs. A successful check grants no commands.
use super::*;

const CHALLENGE_MS: u64 = 30_000;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    head: Head,
    device: Computer,
    nonce: Key,
    issued: u64,
}

/// Retained by the receiving connection only. Consumed on any answer.
pub struct PendingLink {
    challenge: Challenge,
    binding: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    service: Signed,
    link: Signed,
}

/// Connection-local evidence. Revalidate with the active replica on each use.
pub struct Link {
    head: Head,
    device: Computer,
    binding: Key,
    issued: u64,
    deadline: u64,
}

impl PendingLink {
    pub fn challenge(&self) -> &Challenge {
        &self.challenge
    }
}

impl Challenge {
    fn document(&self, binding: Key, role: &str) -> Value {
        json!({"domain":DOMAIN, "kind":"alfred.link.v1", "challenge":self,
            "binding":binding, "role":role})
    }
}

impl Replica<'_> {
    pub fn start_link(
        &mut self,
        remote_endpoint: Key,
        binding: Key,
        now: u64,
    ) -> Result<PendingLink, String> {
        if self.site != Site::Home || binding == [0; 32] || self.current_until(now)?.is_none() {
            return Err("An active Alfred home connection is required".into());
        }
        let device = self
            .view()
            .members
            .values()
            .find(|m| m.device.endpoint == remote_endpoint)
            .ok_or("This endpoint is not on the current Alfred list")?
            .device;
        let mut nonce = [0; 32];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "Cannot start Alfred link")?;
        Ok(PendingLink {
            challenge: Challenge {
                head: self.head(),
                device,
                nonce,
                issued: now,
            },
            binding,
        })
    }

    fn checked_link(
        &mut self,
        challenge: &Challenge,
        binding: Key,
        now: u64,
    ) -> Result<Link, String> {
        if binding == [0; 32]
            || challenge.head != self.head()
            || now
                .checked_sub(challenge.issued)
                .is_none_or(|age| age >= CHALLENGE_MS)
        {
            return Err("Expired or changed Alfred link".into());
        }
        let deadline = self
            .current_until(now)?
            .ok_or("Waiting for current Alfred membership")?;
        Ok(Link {
            head: self.head(),
            binding,
            device: challenge.device,
            issued: challenge.issued,
            deadline,
        })
    }

    pub fn answer_link(
        &mut self,
        remote_home: Key,
        binding: Key,
        challenge: &Challenge,
        service: &Ed25519KeyPair,
        link: &Ed25519KeyPair,
        now: u64,
    ) -> Result<(Response, Link), String> {
        if self.site != Site::Computer(challenge.device) || remote_home != self.roots.home {
            return Err("Wrong Alfred home or computer".into());
        }
        let session = self.checked_link(challenge, binding, now)?;
        ensure_key(challenge.device.service, service)?;
        ensure_key(challenge.device.link, link)?;
        Ok((
            Response {
                service: sign(service, &challenge.document(binding, "service"))?,
                link: sign(link, &challenge.document(binding, "link"))?,
            },
            session,
        ))
    }

    pub fn finish_link(
        &mut self,
        pending: PendingLink,
        response: Response,
        now: u64,
    ) -> Result<Link, String> {
        if self.site != Site::Home {
            return Err("Only the home accepts computer links".into());
        }
        let PendingLink { challenge, binding } = pending;
        let session = self.checked_link(&challenge, binding, now)?;
        check(
            &challenge.device.service,
            &response.service,
            &challenge.document(binding, "service"),
        )?;
        check(
            &challenge.device.link,
            &response.link,
            &challenge.document(binding, "link"),
        )?;
        Ok(session)
    }

    pub fn check_link(
        &mut self,
        link: &Link,
        remote: Key,
        binding: Key,
        now: u64,
    ) -> Result<(), String> {
        let peer_matches = match self.site {
            Site::Computer(d) => d == link.device && remote == self.roots.home,
            Site::Home => link.device.endpoint == remote,
            Site::Phone => false,
        };
        if self.current_until(now)?.is_none()
            || !peer_matches
            || link.head != self.head()
            || link.binding != binding
            || now < link.issued
            || now >= link.deadline
        {
            return Err("Alfred link is no longer current".into());
        }
        Ok(())
    }
}
