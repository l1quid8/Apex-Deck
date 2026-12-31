//! Work is scoped to the original join, never just a service key or a list
//! revision. A scope is an address only. Recheck the live link on each use.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub alfred: Id,
    pub home: Key,
    pub machine: Key,
    pub agreement: Id,
}

impl Replica<'_> {
    /// The list may have advanced while a signed message waited offline.
    /// It must still describe the same uninterrupted computer agreement.
    /// A transport link alone is never evidence of a Send gesture.
    pub fn check_message_origin(
        &mut self,
        scope: Scope,
        issued_on: Head,
        at_home: bool,
        now: u64,
    ) -> Result<(), String> {
        match (self.site, at_home) {
            (Site::Home, true) => (),
            (Site::Computer(d), false) if d.service == scope.machine => (),
            _ => return Err("Wrong Alfred message endpoint".into()),
        }
        self.check_original_member(scope, issued_on, now)
    }

    /// On the target, verify the origin of a forwarded request separately
    /// from the home link. This does not grant local Send or work authority.
    pub fn check_forwarded_sender(
        &mut self,
        link: &Link,
        peer: Key,
        binding: Key,
        scope: Scope,
        issued_on: Head,
        now: u64,
    ) -> Result<(), String> {
        self.check_work_link(link, peer, binding, false, now)?;
        self.check_original_member(scope, issued_on, now)
    }

    fn check_original_member(
        &mut self,
        scope: Scope,
        issued_on: Head,
        now: u64,
    ) -> Result<(), String> {
        if self.current_until(now)?.is_none() {
            return Err("Alfred membership is no longer current".into());
        }
        let original = self.at(issued_on)?;
        let member = original
            .members
            .get(&scope.machine)
            .ok_or("Unknown Alfred sender")?;
        if original.stopped
            || self.work_scope(member) != scope
            || self
                .history
                .iter()
                .skip(issued_on.revision as usize + 1)
                .any(|view| {
                    view.stopped
                        || view.members.get(&scope.machine).is_none_or(|m| {
                            m.device != member.device || self.work_scope(m) != scope
                        })
                })
        {
            return Err("The Alfred sender's agreement changed".into());
        }
        Ok(())
    }

    /// Local cleanup may be retried after disconnect or a lost Off reply.
    pub fn retired_work(&self) -> Option<Scope> {
        let (Site::Computer(device), Record::Removed { attempt, .. }) =
            (self.site, &self.local.record)
        else {
            return None;
        };
        Some(Scope {
            alfred: self.roots.alfred,
            home: self.roots.home,
            machine: device.service,
            agreement: attempt.id,
        })
    }

    fn work_scope(&self, member: &Member) -> Scope {
        Scope {
            alfred: self.roots.alfred,
            home: self.roots.home,
            machine: member.device.service,
            agreement: member.attempt.id,
        }
    }

    /// Include sleeping members for routing. No link or work authority is
    /// implied by a match in the returned index.
    pub fn work_routes(&mut self, now: u64) -> Result<(Key, BTreeMap<Key, Scope>), String> {
        if self.site != Site::Home || self.current_until(now)?.is_none() {
            return Err("Expected a current Alfred home".into());
        }
        let routes = self
            .view()
            .members
            .iter()
            .map(|(key, member)| (*key, self.work_scope(member)))
            .collect();
        Ok((self.roots.home, routes))
    }

    /// Native routing hint only. Each new stream still needs its own proof.
    pub fn work_endpoint(&mut self, target: Scope, now: u64) -> Result<Key, String> {
        if self.site != Site::Home || self.current_until(now)?.is_none() {
            return Err("Expected a current Alfred home".into());
        }
        self.view()
            .members
            .get(&target.machine)
            .filter(|m| self.work_scope(m) == target)
            .map(|m| m.device.endpoint)
            .ok_or_else(|| "Changed Alfred work agreement".into())
    }

    /// The native caller supplies the peer and exporter from the same
    /// connection. Check both ends independently before exchanging work.
    pub fn check_work_link(
        &mut self,
        link: &Link,
        peer: Key,
        binding: Key,
        at_home: bool,
        now: u64,
    ) -> Result<Scope, String> {
        self.check_link(link, peer, binding, now)?;
        let member = match (self.site, at_home) {
            (Site::Home, true) => self
                .view()
                .members
                .values()
                .find(|m| m.device.endpoint == peer),
            (Site::Computer(d), false) => self.view().members.get(&d.service),
            _ => None,
        };
        member
            .map(|m| self.work_scope(m))
            .ok_or_else(|| "Wrong Alfred work endpoint".into())
    }
}
