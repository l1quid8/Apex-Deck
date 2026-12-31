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
