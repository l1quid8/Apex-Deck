//! A move has two authorities. Only the original desktop can export its agent.
//! Only the authenticated paired client named in the signed route can import it
//! or release that exact import. No request changes the daemon's policy.
use super::*;
use serde_json::Value;

pub(crate) enum Mode {
    Fixed(Authority),
    Paired(Arc<dyn Pairing>, usize),
}

pub trait Pairing: Send + Sync {
    fn endpoint(&self, client: Option<&str>) -> Result<String>;
    fn identity(&self, route: &Route, role: Role) -> Result<Arc<dyn Identity>>;
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Locations {
    host_id: String,
    endpoint_id: String,
    client_endpoint_id: Option<String>,
    pending: Vec<PendingMove>,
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

    pub fn supports_agent_locations(&self) -> bool {
        matches!(self.owner_transfer.get(), Some(Mode::Paired(..)))
    }

    pub(crate) fn transfer_command(
        &self,
        request: Request,
        expected: Option<String>,
        client: Option<String>,
    ) -> Result<Value> {
        let host = self.local_host_id()?;
        if expected.as_ref().is_some_and(|id| *id != host) {
            return Err("The paired machine changed. Reopen setup.".into());
        }
        let Some(Mode::Paired(pairing, limit)) = self.owner_transfer.get() else {
            if !self.owner_transfer_admitted(client.as_deref())
                || matches!(
                    request,
                    Request::Locations | Request::InspectRoute { .. } | Request::CancelOffer { .. }
                )
            {
                return Err(MISMATCH.into());
            }
            return serde_json::to_value(self.personal_transfer(request)?)
                .map_err(|_| INVALID.into());
        };
        // from_device_json derives client from the live transport, never the payload.
        if expected.is_some() != client.is_some() {
            return Err(MISMATCH.into());
        }
        if matches!(request, Request::Locations) {
            let endpoint = pairing.endpoint(client.as_deref())?;
            let locations = self.move_locations(host, endpoint, client)?;
            return serde_json::to_value(locations).map_err(|_| INVALID.into());
        }
        let route = request.route()?;
        let role = match client {
            None if host == route.source_host_id => Role::Source,
            Some(id) if id == route.client_endpoint_id && host == route.destination_host_id => {
                Role::Destination
            }
            _ => return Err(MISMATCH.into()),
        };
        let identity = pairing.identity(route, role)?;
        let authority = self.transfer_authority(role, route.clone(), identity, *limit, true)?;
        serde_json::to_value(self.transfer_with(&authority, request)?).map_err(|_| INVALID.into())
    }

    fn move_locations(
        &self,
        host_id: String,
        endpoint_id: String,
        client_endpoint_id: Option<String>,
    ) -> Result<Locations> {
        let doc = self.store().personal()?.unwrap_or_default();
        let mut pending = Vec::new();
        let mut providers = Vec::new();
        if client_endpoint_id.is_none() {
            for entry in read::<Transition>(&doc)? {
                if !entry.plan.paired || !matches!(entry.phase, Phase::Offered | Phase::Frozen) {
                    continue;
                }
                let route = &entry.plan.route;
                let a = find(&doc, &host_id, &route.source_assistant_id)?;
                pending.push(PendingMove {
                    route: route.clone(),
                    name: a.name.clone(),
                    target_id: entry.plan.target_id(),
                    can_cancel: entry.phase == Phase::Offered,
                });
            }
        } else {
            // Send display names and selectors only. The complete config is
            // always resolved on this machine and checked again at activation.
            for (id, profile) in self.move_profiles()? {
                providers.push(MoveProvider {
                    id,
                    name: profile.display_name,
                });
            }
            for a in &doc.assistants {
                if a.host_id != host_id {
                    continue;
                }
                if let Ok(profile) = ready_provider(a) {
                    providers.push(MoveProvider {
                        id: a.id.clone(),
                        name: format!("{} · {}", profile.display_name, a.name),
                    });
                }
            }
        }
        Ok(Locations {
            host_id,
            endpoint_id,
            client_endpoint_id,
            pending,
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
    ) -> Result<()> {
        for entry in read::<Transition>(doc)? {
            if entry.phase == Phase::Active && entry.plan.target_id() == route.source_assistant_id {
                return Err(
                    "Return this agent to the original computer before choosing a new location."
                        .into(),
                );
            }
            if matches!(entry.phase, Phase::Offered | Phase::Frozen)
                && entry.plan.route.source_assistant_id == route.source_assistant_id
                && (!entry.plan.paired || &entry.plan.route != route)
            {
                return Err("Resume the existing move for this agent first.".into());
            }
        }
        Ok(())
    }
}
