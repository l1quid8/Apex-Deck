//! Local moves require the signed desktop. A paired controller can move
//! only the agents it created or brought to this host. The signed route
//! pins which sides are reached over the paired transport.
use super::*;
use serde_json::Value;

pub(crate) enum Mode {
    Fixed(Authority),
    Paired(Arc<dyn Pairing>, usize),
}

pub trait Pairing: Send + Sync {
    fn commit_creation(
        &self,
        client: &DevicePeer,
        save: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()>;
    fn endpoint(&self, client: Option<&DevicePeer>) -> Result<String>;
    fn identity(&self, route: &Route, role: Role) -> Result<Arc<dyn Identity>>;
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Locations {
    host_id: String,
    endpoint_id: String,
    client_endpoint_id: Option<String>,
    pending: Vec<PendingMove>,
    arrivals: Vec<PendingMove>,
    movable: Vec<String>,
    providers: Vec<MoveProvider>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PendingMove {
    route: Route,
    name: String,
    target_id: String,
    can_cancel: bool,
}

#[derive(Serialize, JsonSchema)]
struct MoveProvider {
    id: String,
    name: String,
}

impl Request {
    fn route(&self) -> Result<&Route> {
        match self {
            Self::Locations | Self::Inspect => Err(MISMATCH.into()),
            Self::InspectRoute { route } | Self::CancelOffer { route, .. } => Ok(route),
            _ => Ok(&self.approval()?.route),
        }
    }

    pub(super) fn approval(&self) -> Result<&Approval> {
        match self {
            Self::Locations
            | Self::Inspect
            | Self::InspectRoute { .. }
            | Self::CancelOffer { .. } => Err(MISMATCH.into()),
            Self::ReadPiece { approval, .. }
            | Self::AcceptPiece { approval, .. }
            | Self::ClearPieces { approval }
            | Self::ReviewSchedule { approval, .. }
            | Self::Offer { approval, .. }
            | Self::Stage { approval, .. }
            | Self::Discard { approval }
            | Self::Freeze { approval, .. }
            | Self::Activate { approval, .. }
            | Self::PrepareReturn { approval, .. }
            | Self::CheckReturn { approval, .. }
            | Self::Release { approval, .. }
            | Self::AcknowledgeReturn { approval, .. }
            | Self::Restore { approval, .. } => Ok(approval),
        }
    }
}

fn ready_provider(a: &PersonalAssistant) -> Result<&ParticipantConfig> {
    if a.archived_at.is_some() || a.privacy.local_only || !a.privacy.allowed_endpoints.is_empty() {
        return Err("Choose a provider on the destination that allows this move.".into());
    }
    let profile = a
        .profile
        .as_ref()
        .ok_or("Set up a provider on the destination before moving.")?;
    apex_adapters::assistant_profile_ok(profile)?;
    Ok(profile)
}

const CREATOR: &str = "ownerTransferCreator";

pub(crate) fn remember_creator(a: &mut PersonalAssistant, client: &str) -> Result<()> {
    a.extra
        .insert(CREATOR.into(), Value::String(digest(&client)?));
    Ok(())
}

impl Route {
    fn accepts(&self, role: Role, client: Option<&str>) -> bool {
        let local = match role {
            Role::Source => self.controller.is_none(),
            Role::Destination => self.controller == Some(Controller::Destination),
        };
        if local {
            client.is_none()
        } else {
            client == Some(&self.client_endpoint_id)
        }
    }
}

fn controlled(a: &PersonalAssistant, client: &str, records: &[Transition]) -> Result<bool> {
    Ok(
        a.extra.get(CREATOR).and_then(Value::as_str) == Some(digest(&client)?.as_str())
            || records.iter().any(|entry| {
                entry.phase == Phase::Active
                    && entry.plan.paired
                    && entry.plan.target_id() == a.id
                    && entry.plan.route.client_endpoint_id == client
            }),
    )
}

impl Host {
    pub fn enable_agent_locations(
        &self,
        pairing: Arc<dyn Pairing>,
        max_packet: usize,
    ) -> Result<()> {
        self.owner_transfer
            .set(Mode::Paired(pairing, max_packet))
            .map_err(|_| MISMATCH.into())
    }

    pub(crate) fn commit_creation(
        &self,
        creator: &DevicePeer,
        save: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        let Some(Mode::Paired(pairing, _)) = self.owner_transfer.get() else {
            return Err(MISMATCH.into());
        };
        pairing.commit_creation(creator, save)
    }

    pub fn supports_agent_locations(&self) -> bool {
        matches!(self.owner_transfer.get(), Some(Mode::Paired(..)))
    }

    pub(crate) fn transfer_command(
        &self,
        request: Request,
        expected: Option<String>,
        peer: Option<DevicePeer>,
    ) -> Result<Value> {
        let host = self.local_host_id()?;
        let client = peer.as_ref().map(|peer| peer.id.as_str());
        if expected.as_ref().is_some_and(|id| *id != host) || expected.is_some() != client.is_some()
        {
            return Err("The paired machine changed. Reopen setup.".into());
        }
        let (pairing, limit) = match self.owner_transfer.get() {
            None => return Err(MISMATCH.into()),
            Some(Mode::Paired(pairing, limit)) => (pairing, limit),
            Some(Mode::Fixed(authority)) => {
                if !self.owner_transfer_admitted(client)
                    || matches!(
                        request,
                        Request::Locations
                            | Request::InspectRoute { .. }
                            | Request::CancelOffer { .. }
                    )
                {
                    return Err(MISMATCH.into());
                }
                return serde_json::to_value(self.transfer_with(
                    authority,
                    request,
                    peer.as_ref(),
                )?)
                .map_err(|_| INVALID.into());
            }
        };
        if matches!(request, Request::Locations) {
            let endpoint = pairing.endpoint(peer.as_ref())?;
            let locations = self.move_locations(host, endpoint, client.map(str::to_owned))?;
            return serde_json::to_value(locations).map_err(|_| INVALID.into());
        }
        let route = request.route()?;
        let role = if host == route.source_host_id {
            Role::Source
        } else {
            Role::Destination
        };
        if !route.accepts(role, client) {
            return Err(MISMATCH.into());
        }
        let identity = pairing.identity(route, role)?;
        let authority = self.transfer_authority(role, route.clone(), identity, *limit, true)?;
        serde_json::to_value(self.transfer_with(&authority, request, peer.as_ref())?)
            .map_err(|_| INVALID.into())
    }

    fn move_locations(
        &self,
        host_id: String,
        endpoint_id: String,
        client_endpoint_id: Option<String>,
    ) -> Result<Locations> {
        let doc = self.store().personal()?.unwrap_or_default();
        let mut pending = Vec::new();
        let mut arrivals = Vec::new();
        let mut movable = Vec::new();
        let mut providers = Vec::new();
        let records = read::<Transition>(&doc)?;
        let client = client_endpoint_id.as_deref();
        for entry in records.iter().filter(|e| e.plan.paired) {
            let route = &entry.plan.route;
            let target_id = entry.plan.target_id();
            if matches!(entry.phase, Phase::Offered | Phase::Frozen)
                && route.accepts(Role::Source, client)
            {
                let a = find(&doc, &host_id, &route.source_assistant_id)?;
                pending.push(PendingMove {
                    route: route.clone(),
                    name: a.name.clone(),
                    target_id,
                    can_cancel: entry.phase == Phase::Offered,
                });
            } else if entry.phase == Phase::Active && route.accepts(Role::Destination, client) {
                let a = find(&doc, &host_id, &target_id)?;
                if a.archived_at.is_none() {
                    arrivals.push(PendingMove {
                        route: route.clone(),
                        name: a.name.clone(),
                        target_id,
                        can_cancel: false,
                    });
                }
            }
        }
        // Only selectors leave this machine. Resolve the complete profile here
        // again at activation. A source can also receive a later direct move.
        for (id, profile) in self.move_profiles()? {
            providers.push(MoveProvider {
                id,
                name: profile.display_name,
            });
        }
        for a in doc
            .assistants
            .iter()
            .filter(|a| a.host_id == host_id && a.archived_at.is_none())
        {
            if let Some(id) = client {
                if controlled(a, id, &records)? {
                    movable.push(a.id.clone());
                }
            }
            if let Ok(profile) = ready_provider(a) {
                providers.push(MoveProvider {
                    id: a.id.clone(),
                    name: format!("{} · {}", profile.display_name, a.name),
                });
            }
        }
        Ok(Locations {
            host_id,
            endpoint_id,
            client_endpoint_id,
            pending,
            arrivals,
            movable,
            providers,
        })
    }

    fn move_profiles(&self) -> Result<Vec<(String, ParticipantConfig)>> {
        let mut profiles = Vec::new();
        for profile in self.chat_saved_profiles()? {
            if apex_adapters::assistant_profile_ok(&profile).is_ok() {
                profiles.push((format!("profile:{}", digest(&profile.id)?), profile));
            }
        }
        Ok(profiles)
    }

    pub(super) fn move_provider(
        &self,
        doc: &PersonalDocument,
        route: &Route,
    ) -> Result<(ParticipantConfig, u64)> {
        if self.supports_agent_locations() && route.profile_assistant_id.starts_with("profile:") {
            let mut matching = self
                .move_profiles()?
                .into_iter()
                .filter(|(id, _)| *id == route.profile_assistant_id);
            let (_, profile) = matching
                .next()
                .filter(|_| matching.next().is_none())
                .ok_or("The destination provider changed. Review the move again.")?;
            return Ok((profile, 0));
        }
        let a = find(doc, &route.destination_host_id, &route.profile_assistant_id)?;
        Ok((ready_provider(a)?.clone(), a.revision))
    }

    pub(super) fn check_provider(
        &self,
        doc: &PersonalDocument,
        plan: &Plan,
    ) -> Result<ParticipantConfig> {
        let (profile, revision) = self.move_provider(doc, &plan.route)?;
        if revision != plan.provider_revision || digest(&profile)? != plan.provider_digest {
            return Err(
                "The destination provider changed. Return the copy and preview again.".into(),
            );
        }
        Ok(profile)
    }

    pub(super) fn check_route_available(
        &self,
        doc: &PersonalDocument,
        route: &Route,
        peer: Option<&DevicePeer>,
    ) -> Result<()> {
        let records = read::<Transition>(doc)?;
        if let Some(peer) = peer {
            let a = find(doc, &route.source_host_id, &route.source_assistant_id)?;
            if !self.supports_agent_locations() || !controlled(a, &peer.id, &records)? {
                return Err(
                    "Use the desktop that created or moved this agent to this machine.".into(),
                );
            }
        }
        for entry in &records {
            if entry.phase == Phase::Active
                && entry.plan.target_id() == route.source_assistant_id
                && (!entry.plan.paired || !self.supports_agent_locations())
            {
                return Err("Finish the managed move before choosing a new location.".into());
            }
            if matches!(entry.phase, Phase::Offered | Phase::Frozen)
                && entry.plan.route.source_assistant_id == route.source_assistant_id
                && (entry.plan.paired != self.supports_agent_locations()
                    || &entry.plan.route != route)
            {
                return Err("Resume the existing move for this agent first.".into());
            }
        }
        Ok(())
    }
}
