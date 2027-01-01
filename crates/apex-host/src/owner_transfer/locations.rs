//! Local moves require the signed desktop. A paired controller can move
//! only agents it created, brought here or recovered with operator approval. The signed route
//! pins which sides are reached over the paired transport.
use super::*;
use serde_json::Value;

pub(crate) enum Mode {
    Fixed(Authority),
    Paired(Arc<dyn Pairing>, usize),
}

pub trait Pairing: Send + Sync {
    fn recovery_uid(&self) -> Option<u32> {
        None
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    return_receipts: Vec<PendingReturnReceipt>,
    movable: Vec<String>,
    recovery: Vec<OwnerRecovery>,
    providers: Vec<MoveProvider>,
}

// A released copy is never a resumable move or a writable arrival. Expose
// only the coordinates needed to fetch the signed receipt from its owner.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PendingReturnReceipt {
    revision: u64,
    digest: String,
    route: Route,
    target_id: String,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PendingMove {
    route: Route,
    name: String,
    target_id: String,
    can_cancel: bool,
    #[serde(default, skip_serializing_if = "fixed")]
    needs_receipt: bool,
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
            Self::InspectRoute { route }
            | Self::ReturnReceipt { route, .. }
            | Self::CancelOffer { route, .. } => Ok(route),
            _ => Ok(&self.approval()?.route),
        }
    }

    pub(super) fn approval(&self) -> Result<&Approval> {
        match self {
            Self::Locations
            | Self::Inspect
            | Self::InspectRoute { .. }
            | Self::ReturnReceipt { .. }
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
            | Self::ActivationReceipt { approval }
            | Self::AcknowledgeActivation { approval, .. }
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

/// A template may be displayed to a paired desktop. Only an administrator
/// can supply the matching grant, via a protected file at daemon startup.
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredOwnerRecovery")]
pub struct OwnerRecovery {
    uid: u32,
    host_id: String,
    endpoint_id: String,
    assistant_id: String,
    created_at: u64,
    client_endpoint_id: String,
    pairing_revision: u64,
}

fn unclaimed(a: &PersonalAssistant, records: &[Transition]) -> bool {
    !a.extra.contains_key(CREATOR)
        && a.created_at != 0
        && !a.privacy.local_only
        && a.privacy.allowed_endpoints.is_empty()
        && a.archived_at.is_none()
        && !crate::one_alfred::handoff::quiet(a)
        && !crate::one_alfred::handoff::has_history(a)
        && !records.iter().any(|entry| {
            entry.plan.target_id() == a.id || entry.plan.route.source_assistant_id == a.id
        })
}

impl Host {
    /// Called only by the operator provisioning path. Never a wire request.
    pub fn recover_agent_owner(
        &self,
        read_grant: impl Fn() -> Result<OwnerRecovery>,
    ) -> Result<()> {
        let Some(Mode::Paired(pairing, _)) = self.owner_transfer.get() else {
            return Err(MISMATCH.into());
        };
        let grant = read_grant()?;
        let peer = DevicePeer {
            id: grant.client_endpoint_id.clone(),
            revision: grant.pairing_revision,
        };
        let _guard = personal::authority_guard(self.store().folder());
        if Some(grant.uid) != pairing.recovery_uid()
            || self.local_host_id()? != grant.host_id
            || peer.id.is_empty()
            || peer.id == grant.endpoint_id
            || pairing.endpoint(Some(&peer))? != grant.endpoint_id
        {
            return Err(MISMATCH.into());
        }
        let mut doc = self.store().personal()?.ok_or(CHANGED)?;
        let a = find(&doc, &grant.host_id, &grant.assistant_id)?;
        if a.created_at != grant.created_at || !unclaimed(a, &read::<Transition>(&doc)?) {
            return Err(CHANGED.into());
        }
        let a = doc
            .assistants
            .iter_mut()
            .find(|a| a.id == grant.assistant_id)
            .ok_or(CHANGED)?;
        remember_creator(a, &peer.id)?;
        a.revision = next(a.revision)?;
        let revision = a.revision;
        pieces::document_size(&doc)?;
        pairing.commit_creation(&peer, &mut || {
            if read_grant()? != grant {
                return Err(CHANGED.into());
            }
            self.store().save_personal(&doc)
        })?;
        self.emit_personal_changed(&grant.assistant_id, revision);
        Ok(())
    }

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
                            | Request::ActivationReceipt { .. }
                            | Request::ReturnReceipt { .. }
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
            let locations =
                self.move_locations(host, endpoint, peer.as_ref(), pairing.recovery_uid())?;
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
        if let Request::ReturnReceipt { target_id, .. } = &request {
            // A later move can lock the agent again. Sign only the exact
            // saved restoration, without inspecting or opening the current copy.
            if role != Role::Source {
                return Err(MISMATCH.into());
            }
            let _guard = personal::authority_guard(self.store().folder());
            let doc = self.store().personal()?.ok_or(CHANGED)?;
            let records = read::<Transition>(&doc)?;
            let restored = records
                .iter()
                .find(|entry| {
                    entry.plan.paired
                        && entry.plan.route == *route
                        && entry.plan.target_id() == *target_id
                        && entry.phase == Phase::Restored
                })
                .and_then(|entry| entry.restored.as_ref())
                .ok_or(CHANGED)?;
            let mut receipt = None;
            authority.identity.commit(peer.as_ref(), &mut || {
                receipt = Some(restored.proof(&authority)?);
                Ok(())
            })?;
            return serde_json::to_value(receipt.ok_or(CHANGED)?).map_err(|_| INVALID.into());
        }
        if let Request::ActivationReceipt { approval } = &request {
            // A forwarded agent may be frozen on this machine. Prove only the
            // earlier commit, without opening its current state for a return.
            if role != Role::Destination
                || approval.phase != Phase::Frozen
                || approval.attempt.is_empty()
            {
                return Err(MISMATCH.into());
            }
            let _guard = personal::authority_guard(self.store().folder());
            let doc = self.store().personal()?.ok_or(CHANGED)?;
            let entry = read::<Transition>(&doc)?
                .into_iter()
                .rev()
                .find(|e| e.plan.paired && e.plan.route == *route)
                .ok_or(CHANGED)?;
            let plan = entry.plan;
            if entry.phase != Phase::Active
                || plan.attempt != approval.attempt
                || plan.digest != approval.digest
                || next(plan.source_revision)? != approval.revision
            {
                return Err(CHANGED.into());
            }
            find(&doc, &host, &plan.target_id())?;
            let mut receipt = None;
            authority.identity.commit(peer.as_ref(), &mut || {
                receipt = Some(plan.active_receipt(&authority)?);
                Ok(())
            })?;
            return serde_json::to_value(receipt.ok_or(CHANGED)?).map_err(|_| INVALID.into());
        }
        serde_json::to_value(self.transfer_with(&authority, request, peer.as_ref())?)
            .map_err(|_| INVALID.into())
    }

    fn move_locations(
        &self,
        host_id: String,
        endpoint_id: String,
        peer: Option<&DevicePeer>,
        recovery_uid: Option<u32>,
    ) -> Result<Locations> {
        let doc = self.store().personal()?.unwrap_or_default();
        let mut pending = Vec::new();
        let mut arrivals = Vec::new();
        let mut return_receipts = Vec::new();
        let mut movable = Vec::new();
        let mut providers = Vec::new();
        let records = read::<Transition>(&doc)?;
        let mut recovery = Vec::new();
        let client = peer.map(|p| p.id.as_str());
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
                    needs_receipt: entry.phase == Phase::Frozen && entry.folded.is_none(),
                });
            } else if entry.phase == Phase::Released
                && entry.revision > 0
                && !entry.compacted
                && route.accepts(Role::Destination, client)
            {
                return_receipts.push(PendingReturnReceipt {
                    revision: entry.revision,
                    digest: entry.digest.clone(),
                    route: route.clone(),
                    target_id,
                });
            } else if entry.phase == Phase::Active && route.accepts(Role::Destination, client) {
                let a = find(&doc, &host_id, &target_id)?;
                if a.archived_at.is_none() {
                    arrivals.push(PendingMove {
                        route: route.clone(),
                        name: a.name.clone(),
                        target_id,
                        can_cancel: false,
                        needs_receipt: false,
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
            if let Some(peer) = peer {
                if controlled(a, &peer.id, &records)? {
                    movable.push(a.id.clone());
                } else if let Some(uid) = recovery_uid.filter(|_| unclaimed(a, &records)) {
                    recovery.push(OwnerRecovery {
                        uid,
                        host_id: host_id.clone(),
                        endpoint_id: endpoint_id.clone(),
                        assistant_id: a.id.clone(),
                        created_at: a.created_at,
                        client_endpoint_id: peer.id.clone(),
                        pairing_revision: peer.revision,
                    });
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
            client_endpoint_id: client.map(str::to_owned),
            recovery,
            pending,
            arrivals,
            return_receipts,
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
