mod locations;
pub(crate) use locations::remember_creator;
pub(crate) use locations::Mode;
pub use locations::{Locations, OwnerRecovery, Pairing};
mod files;
mod pieces;
mod schedules;
mod snapshot;
pub use files::Asset;
pub use schedules::{Binding, Review};
pub(crate) use snapshot::carried_worker_cost;

use crate::{
    personal::{self, PersonalAssistant, PersonalDocument},
    Host,
};
use apex_core::ParticipantConfig;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

type Result<T> = std::result::Result<T, String>;
pub(crate) const PREVIOUS_MACHINE: &str = "Previous machine";
const KEY: &str = "alfredOwnerTransferV1";
const CHANGED: &str = "The transfer or assistant changed. Check both machines again.";
const MISMATCH: &str = "This transfer does not match the two authorized machines.";
const INVALID: &str =
    "The transfer checkpoint could not be verified. Both machines must be checked.";
const DOMAIN: &[u8] = b"apex-deck/alfred-owner-transfer/v1\0";

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredTransferRoute")]
pub struct Route {
    pub source_host_id: String,
    pub source_endpoint_id: String,
    pub source_assistant_id: String,
    pub destination_host_id: String,
    pub destination_endpoint_id: String,
    pub profile_assistant_id: String,
    pub client_endpoint_id: String,
    // Omission preserves existing source-controlled receipts byte for byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<Controller>,
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AlfredTransferController")]
pub enum Controller {
    Destination,
    Paired,
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AlfredTransferRole")]
pub enum Role {
    Source,
    Destination,
}

/// Captured by the authenticated transport. Never accepted from a request.
#[derive(Debug, Clone)]
pub struct DevicePeer {
    pub id: String,
    pub revision: u64,
}

pub trait Identity: Send + Sync {
    fn sign(&self, bytes: &[u8]) -> String;
    fn verify_peer(&self, bytes: &[u8], signature: &str) -> bool;
    fn attempt(&self) -> Result<String>;
    fn commit(&self, peer: Option<&DevicePeer>, save: &mut dyn FnMut() -> Result<()>)
        -> Result<()>;
}

pub(crate) struct Authority {
    role: Role,
    route: Route,
    identity: Arc<dyn Identity>,
    max_packet: usize,
    inbox: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredTransferProof")]
pub struct Proof {
    pub body: String,
    pub signature: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AlfredTransferPhase")]
pub enum Phase {
    Ready,
    Offered,
    Staged,
    Frozen,
    Active,
    Released,
    Restored,
    Discarded,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredTransferApproval")]
pub struct Approval {
    pub route: Route,
    pub phase: Phase,
    pub attempt: String,
    pub revision: u64,
    pub digest: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "step",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "AlfredTransferRequest")]
pub enum Request {
    Inspect,
    Locations,
    InspectRoute {
        route: Route,
    },
    CancelOffer {
        route: Route,
        target_id: String,
    },
    ReadPiece {
        approval: Approval,
        index: usize,
    },
    AcceptPiece {
        approval: Approval,
        index: usize,
        proof: Proof,
    },
    ClearPieces {
        approval: Approval,
    },
    ReviewSchedule {
        approval: Approval,
        schedule: Review,
        folder: String,
        argv: Vec<String>,
        confirm_replacement: bool,
    },
    Offer {
        ready: Proof,
        approval: Approval,
        confirm_copy: bool,
        #[serde(default)]
        files: Vec<Asset>,
    },
    Stage {
        offer: Proof,
        approval: Approval,
    },
    Discard {
        approval: Approval,
    },
    Freeze {
        staged: Proof,
        approval: Approval,
        confirm_read_only: bool,
    },
    Activate {
        frozen: Proof,
        approval: Approval,
        confirm_provider: bool,
        confirm_new_access: bool,
    },
    ActivationReceipt {
        approval: Approval,
    },
    AcknowledgeActivation {
        approval: Approval,
        active: Proof,
    },
    PrepareReturn {
        approval: Approval,
        files: Vec<Asset>,
        #[serde(default)]
        index: Option<usize>,
    },
    CheckReturn {
        approval: Approval,
        preview: Proof,
    },
    Release {
        #[serde(default)]
        accepted_return: Option<String>,
        #[serde(default)]
        files: Vec<Asset>,
        approval: Approval,
        confirm_read_only: bool,
    },
    ReturnReceipt {
        route: Route,
        target_id: String,
    },
    AcknowledgeReturn {
        approval: Approval,
        restored: Proof,
    },
    Restore {
        released: Proof,
        approval: Approval,
        confirm_restore: bool,
    },
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredTransferSummary")]
pub struct Summary {
    messages: usize,
    events: usize,
    memories: usize,
    corrections: usize,
    deletions: usize,
    preferences: usize,
    schedules: usize,
    occurrences: u64,
    completed_effects: usize,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(Deserialize))]
#[schemars(rename = "AlfredTransferReport")]
pub struct Report {
    pub role: Role,
    pub approval: Approval,
    pub target_id: Option<String>,
    pub provider: Option<String>,
    pub summary: Option<Summary>,
    pub local_artifacts: usize,
    pub assets: Vec<Asset>,
    pub selected_files: Vec<Asset>,
    pub verified_files: usize,
    pub jobs: Vec<Review>,
    pub bindings: Vec<Binding>,
    pub folder: Option<String>,
    pub received_batch: Option<String>,
    pub received: usize,
    pub blocker: Option<String>,
    pub proof: Option<Proof>,
    pub ready: Option<Proof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_return: Option<String>,
}

fn fixed(paired: &bool) -> bool {
    !*paired
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    #[serde(default, skip_serializing_if = "fixed")]
    paired: bool,
    route: Route,
    attempt: String,
    source_revision: u64,
    source_paused: bool,
    jobs: Vec<Review>,
    assets: Vec<Asset>,
    provider_revision: u64,
    provider_digest: String,
    digest: String,
    summary: Summary,
}
impl Plan {
    fn active_receipt(&self, authority: &Authority) -> Result<Proof> {
        let body = format!("activated:{}", digest(self)?);
        Ok(Proof {
            signature: authority.identity.sign(&signed(&body)),
            body,
            count: 0,
            part: None,
        })
    }

    fn target_id(&self) -> String {
        format!("alfred-{}", self.attempt)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Claim {
    plan: Plan,
    phase: Phase,
    revision: u64,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy: Option<snapshot::Copy>,
    files: Vec<files::Blob>,
    paused: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReturnAttempt {
    generation: u64,
    selection: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Checkpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restored: Option<Restoration>,
    #[serde(default, skip_serializing_if = "fixed")]
    compacted: bool,
    // A frozen source can be restored only from a full signed release once
    // its duplicate history has been folded into the active destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folded: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    returning: Option<ReturnAttempt>,
    plan: Plan,
    phase: Phase,
    revision: u64,
    digest: String,
    paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    staged: Option<snapshot::Copy>,
    files: Vec<files::Blob>,
}

// Confirmation is minted from a committed restoration, never a preview.
// The signed digest also ties it to the precise release, including its files.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Restoration {
    release: String,
    history: String,
}

impl Restoration {
    fn proof(&self, authority: &Authority) -> Result<Proof> {
        let body = serde_json::to_string(self).map_err(|_| INVALID)?;
        let signature = authority
            .identity
            .sign(&signed(&format!("restored:{body}")));
        Ok(Proof {
            body,
            signature,
            count: 0,
            part: None,
        })
    }
}

impl Checkpoint {
    fn fold_source(
        &mut self,
        authority: &Authority,
        proof: Proof,
        doc: &mut PersonalDocument,
        host: &Host,
    ) -> Result<(String, u64)> {
        if self.folded.is_some()
            || proof.count != 0
            || proof.part.is_some()
            || proof.body != format!("activated:{}", digest(&self.plan)?)
            || !authority
                .identity
                .verify_peer(&signed(&proof.body), &proof.signature)
        {
            return Err(MISMATCH.into());
        }
        let id = &self.plan.route.source_assistant_id;
        let a = doc
            .assistants
            .iter_mut()
            .find(|a| a.id == *id)
            .ok_or(CHANGED)?;
        let copy = snapshot::Copy::capture(host, a, true)?;
        if !a.paused
            || a.archived_at.is_none()
            || a.revision != self.revision
            || digest(&copy)? != self.plan.digest
        {
            return Err(CHANGED.into());
        }
        copy.fold_history(a);
        self.folded = Some(digest(&snapshot::Copy::capture(host, a, true)?)?);
        a.revision = next(a.revision)?;
        self.revision = a.revision;
        Ok((id.clone(), a.revision))
    }

    fn acknowledge(
        &mut self,
        authority: &Authority,
        proof: Proof,
        doc: &mut PersonalDocument,
    ) -> Result<(String, u64)> {
        if self.compacted
            || self.revision == 0
            || proof.count != 0
            || proof.part.is_some()
            || !authority.identity.verify_peer(
                &signed(&format!("restored:{}", proof.body)),
                &proof.signature,
            )
        {
            return Err(MISMATCH.into());
        }
        let receipt: Restoration = serde_json::from_str(&proof.body).map_err(|_| INVALID)?;
        let assets: Vec<_> = self.files.iter().map(|f| &f.asset).collect();
        if receipt.release != digest(&(&self.plan, self.revision, &self.digest, assets))? {
            return Err(MISMATCH.into());
        }
        let id = self.plan.target_id();
        let a = doc
            .assistants
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(CHANGED)?;
        if !a.paused || a.archived_at.is_none() || a.revision != self.revision {
            return Err(CHANGED.into());
        }
        // A returned visit remains locked for stale drafts and receipts. Only
        // fold away byte-identical history now saved on the writer. Keep
        // locally enriched records, references, and all files on disk.
        if a.tasks.is_empty()
            && a.responsibilities.is_empty()
            && a.schedules.is_empty()
            && a.admin_receipts.is_empty()
            && a.notices.is_empty()
            && receipt.history == digest(&(&a.messages, &a.events, &a.facts))?
        {
            a.messages.clear();
            a.events.clear();
            a.facts.clear();
        }
        self.files.clear();
        self.compacted = true;
        a.revision = next(a.revision)?;
        self.revision = a.revision;
        Ok((id, a.revision))
    }

    fn verify_stage(&self) -> Result<()> {
        let copy = self.staged.as_ref().ok_or(INVALID)?;
        if digest(copy)? != self.plan.digest
            || copy.summary() != self.plan.summary
            || !self
                .plan
                .assets
                .iter()
                .eq(self.files.iter().map(|f| &f.asset))
        {
            return Err(INVALID.into());
        }
        copy.verify()?;
        files::verify(&self.files)
    }
}

fn digest(value: &impl Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn signed(body: &str) -> Vec<u8> {
    [DOMAIN, body.as_bytes()].concat()
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipts {
    files: Vec<files::Receipt>,
    bindings: Vec<Binding>,
}

fn receipts(a: &PersonalAssistant) -> Result<Receipts> {
    a.extra
        .get("ownerTransferReceipts")
        .map(|value| Receipts::deserialize(value).map_err(|_| INVALID.to_string()))
        .transpose()
        .map(Option::unwrap_or_default)
}
fn save_receipts(a: &mut PersonalAssistant, data: &Receipts) -> Result<()> {
    if !data.files.is_empty() || !data.bindings.is_empty() {
        a.extra.insert(
            "ownerTransferReceipts".into(),
            serde_json::to_value(data).map_err(|_| INVALID)?,
        );
    }
    Ok(())
}

fn install(
    host: &Host,
    a: &mut PersonalAssistant,
    plan: &Plan,
    files: &[files::Blob],
) -> Result<()> {
    let mut history = receipts(a)?;
    history
        .files
        .extend(files::prepare(host, a, &plan.attempt, files)?);
    save_receipts(a, &history)
}

fn next(revision: u64) -> Result<u64> {
    revision.checked_add(1).ok_or_else(|| INVALID.into())
}

fn find<'a>(doc: &'a PersonalDocument, host: &str, id: &str) -> Result<&'a PersonalAssistant> {
    let mut items = doc.assistants.iter().filter(|a| a.id == id);
    items
        .next()
        .filter(|a| a.host_id == host && items.next().is_none())
        .ok_or_else(|| {
            "The selected assistant is missing or belongs to a different machine.".into()
        })
}

#[derive(Deserialize)]
struct Transition {
    digest: String,
    restored: Option<Restoration>,
    folded: Option<String>,
    #[serde(default)]
    compacted: bool,
    plan: Plan,
    phase: Phase,
    revision: u64,
}

fn read<T: serde::de::DeserializeOwned>(doc: &PersonalDocument) -> Result<Vec<T>> {
    match doc.extra.get(KEY) {
        None => Ok(vec![]),
        Some(value) => Vec::deserialize(value).map_err(|_| INVALID.into()),
    }
}

pub(crate) fn reserved(doc: &PersonalDocument) -> Result<std::collections::BTreeSet<String>> {
    Ok(read::<Transition>(doc)?
        .into_iter()
        .filter_map(|entry| match entry.phase {
            Phase::Frozen => Some(entry.plan.route.source_assistant_id),
            Phase::Released if entry.revision > 0 => Some(entry.plan.target_id()),
            _ => None,
        })
        .collect())
}

pub(crate) fn withhold(
    doc: &mut PersonalDocument,
    locked: &std::collections::BTreeSet<String>,
) -> Vec<(usize, PersonalAssistant)> {
    let mut held = vec![];
    if !locked.is_empty() {
        for index in (0..doc.assistants.len()).rev() {
            if locked.contains(&doc.assistants[index].id) {
                held.push((index, doc.assistants.remove(index)));
            }
        }
    }
    held
}

pub(crate) fn put_back(
    doc: &mut PersonalDocument,
    held: Vec<(usize, PersonalAssistant)>,
    locked: &std::collections::BTreeSet<String>,
) -> Result<()> {
    if !locked.is_empty() && doc.assistants.iter().any(|a| locked.contains(&a.id)) {
        return Err("The original assistant is read-only after moving.".into());
    }
    for (index, assistant) in held.into_iter().rev() {
        doc.assistants
            .insert(index.min(doc.assistants.len()), assistant);
    }
    Ok(())
}

fn lock(doc: &mut PersonalDocument, id: &str, copy: &snapshot::Copy) -> Result<(u64, bool)> {
    let a = doc
        .assistants
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or(CHANGED)?;
    copy.save_workers(a)?;
    let paused = a.paused;
    a.archived_at = Some(personal::now());
    a.paused = true;
    a.revision = next(a.revision)?;
    Ok((a.revision, paused))
}

fn require_match(stored: &Checkpoint, phase: Phase, claim: &Claim) -> Result<()> {
    if stored.phase != phase || stored.plan != claim.plan || claim.digest != stored.plan.digest {
        return Err(CHANGED.into());
    }
    Ok(())
}

impl Host {
    pub fn enable_owner_transfer(
        &self,
        role: Role,
        route: Route,
        identity: Arc<dyn Identity>,
        max_packet: usize,
    ) -> Result<()> {
        let authority = self.transfer_authority(role, route, identity, max_packet, false)?;
        self.owner_transfer
            .set(Mode::Fixed(authority))
            .map_err(|_| MISMATCH.into())
    }

    fn transfer_authority(
        &self,
        role: Role,
        route: Route,
        identity: Arc<dyn Identity>,
        max_packet: usize,
        paired: bool,
    ) -> Result<Authority> {
        let id = self.local_host_id()?;
        if [
            &route.source_host_id,
            &route.source_endpoint_id,
            &route.source_assistant_id,
            &route.destination_host_id,
            &route.destination_endpoint_id,
            &route.profile_assistant_id,
            &route.client_endpoint_id,
        ]
        .iter()
        .any(|s| s.trim().is_empty() || s.trim() != **s)
            || (!paired && route.controller.is_some())
            || route.source_host_id == route.destination_host_id
            || route.source_endpoint_id == route.destination_endpoint_id
            || (role == Role::Source && id != route.source_host_id)
            || (role == Role::Destination && id != route.destination_host_id)
        {
            return Err(MISMATCH.into());
        }
        let inbox = if paired {
            format!("alfredTransferPiecesV2-{}", digest(&route)?)
        } else {
            pieces::INBOX.into()
        };
        Ok(Authority {
            role,
            route,
            identity,
            max_packet,
            inbox,
        })
    }

    pub fn owner_transfer_admitted(&self, device: Option<&str>) -> bool {
        let Some(Mode::Fixed(authority)) = self.owner_transfer.get() else {
            return false;
        };
        match authority.role {
            Role::Source => device.is_none(),
            Role::Destination => device == Some(&authority.route.client_endpoint_id),
        }
    }

    #[cfg(test)]
    pub(crate) fn personal_transfer(&self, request: Request) -> Result<Report> {
        let Some(Mode::Fixed(authority)) = self.owner_transfer.get() else {
            return Err("This machine has not enabled this move.".into());
        };
        self.transfer_with(authority, request, None)
    }

    fn transfer_with(
        &self,
        authority: &Authority,
        request: Request,
        peer: Option<&DevicePeer>,
    ) -> Result<Report> {
        let paired = self.supports_agent_locations();
        let route = &authority.route;
        let _admin = match &request {
            Request::Freeze { .. } | Request::Release { .. } | Request::PrepareReturn { .. } => {
                Some(
                    self.personal_admin
                        .admission
                        .try_lock()
                        .map_err(|_| "Wait for the current action or undo to finish.")?,
                )
            }
            _ => None,
        };
        let _guard = personal::authority_guard(self.store().folder());
        let local = self.local_host_id()?;
        let source = authority.role == Role::Source;
        if &local
            != if source {
                &route.source_host_id
            } else {
                &route.destination_host_id
            }
        {
            return Err(MISMATCH.into());
        }
        let mut doc = match self.store().personal()? {
            Some(doc) => doc,
            None if paired && !source => PersonalDocument {
                version: 1,
                ..Default::default()
            },
            None => return Err(CHANGED.into()),
        };
        // Never consult a replacement grant for a queued read or mutation.
        authority.identity.commit(peer, &mut || Ok(()))?;
        let mut records = read::<Checkpoint>(&doc)?;
        // Only receipt delivery can address an older visit. All other
        // commands still operate on the most recent checkpoint for the route.
        let cleanup_index = match &request {
            Request::AcknowledgeReturn { approval, .. }
                if paired && !source && approval.phase == Phase::Released =>
            {
                Some(
                    records
                        .iter()
                        .position(|entry| {
                            entry.plan.paired
                                && entry.plan.route == *route
                                && entry.phase == Phase::Released
                                && entry.plan.attempt == approval.attempt
                        })
                        .ok_or(CHANGED)?,
                )
            }
            _ => None,
        };
        let initial = cleanup_index.or_else(|| {
            records
                .iter()
                .rposition(|j| j.plan.route == *route && j.plan.paired == paired)
        });
        let state = initial.map(|index| &records[index]);
        // Serialize both legs with the same personal document lock. An old
        // return approval cannot release a host while it forwards the agent.
        if source {
            self.check_route_available(&doc, route, peer)?;
        } else if let Some(active) = state.filter(|entry| entry.phase == Phase::Active) {
            if records.iter().any(|child| {
                child.plan.route.source_assistant_id == active.plan.target_id()
                    && matches!(child.phase, Phase::Offered | Phase::Frozen)
            }) {
                return Err("This agent has another move in progress. Resume that move on its current machine.".into());
            }
        }
        let requested = match &request {
            Request::ReadPiece { index, .. } => Some(*index),
            _ => None,
        };
        let mut status = self.report(
            &doc,
            authority,
            state,
            pieces::Page {
                index: requested,
                ..Default::default()
            },
        )?;
        if matches!(request, Request::Inspect | Request::InspectRoute { .. }) {
            if let Some(restored) = state.and_then(|entry| entry.restored.as_ref()) {
                status.proof = Some(restored.proof(authority)?);
            }
            return Ok(status);
        }
        // The original is still the only writer before freeze. Retiring
        // the exact offer needs no response from a lost or removed peer.
        // This check and the normal discard share the lock with Freeze.
        let request = match request {
            Request::CancelOffer { target_id, .. } => {
                if !paired
                    || !source
                    || status.approval.phase != Phase::Offered
                    || status.target_id.as_ref() != Some(&target_id)
                {
                    return Err(CHANGED.into());
                }
                Request::Discard {
                    approval: status.approval.clone(),
                }
            }
            request => request,
        };
        let approval = request.approval()?;
        if *approval != status.approval {
            return Err(CHANGED.into());
        }
        let phase = approval.phase;
        let mut output = pieces::Page::default();
        let mut release_receipt = None;
        let mut replacing_inbox = None;
        let mut checking = None;
        match &request {
            Request::PrepareReturn { files, index, .. } if !source && phase == Phase::Active => {
                let entry = &mut records[initial.ok_or(CHANGED)?];
                let selection = digest(&(approval, files))?;
                if entry
                    .returning
                    .as_ref()
                    .is_none_or(|saved| saved.selection != selection)
                {
                    if index.is_some() {
                        return Err(CHANGED.into());
                    }
                    let generation =
                        next(entry.returning.as_ref().map_or(0, |saved| saved.generation))?;
                    entry.returning = Some(ReturnAttempt {
                        generation,
                        selection,
                    });
                    doc.extra.insert(
                        KEY.into(),
                        serde_json::to_value(&records).map_err(|_| INVALID)?,
                    );
                    pieces::document_size(&doc)?;
                    authority
                        .identity
                        .commit(peer, &mut || self.store().save_personal(&doc))?;
                }
                output.preview = true;
                output.index = *index;
            }
            Request::PrepareReturn { .. } => return Err(CHANGED.into()),
            Request::Release {
                files,
                accepted_return,
                ..
            } if phase == Phase::Active => {
                let selection = digest(&(approval, files))?;
                if state
                    .and_then(|entry| entry.returning.as_ref())
                    .is_none_or(|saved| saved.selection != selection)
                {
                    return Err("Verify this return on the original computer first.".into());
                }
                release_receipt = Some(accepted_return.clone());
            }
            Request::CheckReturn { preview, .. } if source && phase == Phase::Frozen => {
                checking = Some((preview.body.clone(), pieces::framed_document_size(&doc)?));
            }
            Request::CheckReturn { .. } => return Err(CHANGED.into()),
            _ => {}
        }
        let state = initial.map(|index| &records[index]);
        let mut changed = None;
        let mut attachments = Vec::new();
        let mut append = false;
        let checkpoint = match request {
            Request::ReadPiece { .. } if matches!(phase, Phase::Offered | Phase::Released) => {
                return Ok(status)
            }
            Request::AcceptPiece { index, proof, .. }
                if source && phase == Phase::Frozen
                    || !source && matches!(phase, Phase::Ready | Phase::Released) =>
            {
                let expected = if source {
                    Some(status.approval.attempt.as_str())
                } else {
                    None
                };
                authority.receive(&mut doc, &proof, index, expected)?;
                pieces::document_size(&doc)?;
                authority
                    .identity
                    .commit(peer, &mut || self.store().save_personal(&doc))?;
                return self.report(&doc, authority, state, pieces::Page::default());
            }
            Request::ClearPieces { .. } if !source => {
                doc.extra.remove(&authority.inbox);
                authority
                    .identity
                    .commit(peer, &mut || self.store().save_personal(&doc))?;
                return self.report(&doc, authority, state, pieces::Page::default());
            }
            Request::ReviewSchedule {
                schedule,
                folder,
                argv,
                confirm_replacement: true,
                ..
            } if !source && phase == Phase::Active => {
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                let a = doc
                    .assistants
                    .iter_mut()
                    .find(|a| a.host_id == local && a.id == entry.plan.target_id())
                    .ok_or(CHANGED)?;
                snapshot::check_drain(self, a)?;
                schedules::propose(a, &entry.plan, schedule, folder, argv)?;
                a.revision = next(a.revision)?;
                entry.revision = a.revision;
                changed = Some((a.id.clone(), a.revision));
                entry
            }
            Request::Offer {
                ready,
                confirm_copy: true,
                files,
                ..
            } if source && matches!(phase, Phase::Ready | Phase::Restored | Phase::Discarded) => {
                if let Some(reason) = status.blocker {
                    return Err(reason);
                }
                let mut plan = authority.check(&doc, ready, Phase::Ready)?.plan;
                if plan.paired != paired {
                    return Err(MISMATCH.into());
                }
                let a = find(&doc, &local, &route.source_assistant_id)?;
                snapshot::check_drain(self, a)?;
                let copy = snapshot::Copy::capture(self, a, paired)?;
                let files = files::capture(self, a, &files, &status.assets)?;
                plan.assets = files.iter().map(|f| f.asset.clone()).collect();
                plan.source_paused = a.paused;
                plan.jobs = schedules::eligible(a);
                plan.attempt = authority.identity.attempt()?;
                plan.digest = digest(&copy)?;
                plan.summary = copy.summary();
                plan.source_revision = a.revision;
                append = true;
                Checkpoint {
                    phase: Phase::Offered,
                    returning: None,
                    restored: None,
                    compacted: false,
                    folded: None,
                    revision: a.revision,
                    digest: plan.digest.clone(),
                    plan,
                    paused: false,
                    staged: None,
                    files,
                }
            }
            Request::Stage { offer, .. }
                if !source && matches!(phase, Phase::Ready | Phase::Released) =>
            {
                let claim = authority.check(&doc, offer, Phase::Offered)?;
                let plan = claim.plan;
                let copy = claim.copy.ok_or(INVALID)?;
                // The attempt becomes part of the destination agent ID.
                // Only accept the canonical ID format the daemon generates.
                if plan.paired != paired
                    || (paired
                        && (plan.attempt.len() != 32
                            || !plan
                                .attempt
                                .bytes()
                                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))))
                    || plan.digest != claim.digest
                    || plan.summary != copy.summary()
                    || claim.revision != plan.source_revision
                    || doc.assistants.iter().any(|a| a.id == plan.target_id())
                {
                    return Err(INVALID.into());
                }
                if plan.assets
                    != claim
                        .files
                        .iter()
                        .map(|f| f.asset.clone())
                        .collect::<Vec<_>>()
                {
                    return Err(INVALID.into());
                }
                let mut candidate = copy.candidate(&plan, self.check_provider(&doc, &plan)?)?;
                files::prepare(self, &mut candidate, &plan.attempt, &claim.files)?;
                doc.extra.remove(&authority.inbox);
                append = true;
                Checkpoint {
                    phase: Phase::Staged,
                    returning: None,
                    restored: None,
                    compacted: false,
                    folded: None,
                    revision: 0,
                    digest: plan.digest.clone(),
                    plan,
                    paused: false,
                    staged: Some(copy),
                    files: claim.files,
                }
            }
            Request::AcknowledgeActivation { active, .. }
                if paired && source && phase == Phase::Frozen =>
            {
                replacing_inbox = Some(pieces::framed_document_size(&doc)?);
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                changed = Some(entry.fold_source(authority, active, &mut doc, self)?);
                entry
            }
            Request::AcknowledgeReturn { restored, .. }
                if paired && !source && phase == Phase::Released =>
            {
                replacing_inbox = Some(pieces::framed_document_size(&doc)?);
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                changed = Some(entry.acknowledge(authority, restored, &mut doc)?);
                entry
            }
            Request::Discard { .. } if source && phase == Phase::Offered => {
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                entry.files.clear();
                entry.phase = Phase::Discarded;
                entry
            }
            Request::Freeze {
                staged,
                confirm_read_only: true,
                ..
            } if source => {
                let claim = authority.check(&doc, staged, Phase::Staged)?;
                let entry = state.ok_or(CHANGED)?;
                require_match(entry, Phase::Offered, &claim)?;
                let a = find(&doc, &local, &route.source_assistant_id)?;
                snapshot::check_drain(self, a)?;
                let copy = snapshot::Copy::capture(self, a, paired)?;
                if files::capture(self, a, &entry.plan.assets, &status.assets)? != entry.files
                    || a.paused != entry.plan.source_paused
                    || a.revision != entry.plan.source_revision
                    || digest(&copy)? != entry.plan.digest
                {
                    return Err("The original changed after preview. Discard the staged copy and try again.".into());
                }
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                (entry.revision, entry.paused) = lock(&mut doc, &route.source_assistant_id, &copy)?;
                changed = Some((route.source_assistant_id.clone(), entry.revision));
                entry.files.clear();
                entry.phase = Phase::Frozen;
                entry
            }
            Request::Activate {
                frozen,
                confirm_provider: true,
                confirm_new_access: true,
                ..
            } if !source => {
                let claim = authority.check(&doc, frozen, Phase::Frozen)?;
                let entry = state.ok_or(CHANGED)?;
                require_match(entry, Phase::Staged, &claim)?;
                let plan = &entry.plan;
                if claim.revision != next(plan.source_revision)?
                    || doc.assistants.iter().any(|a| a.id == plan.target_id())
                {
                    return Err(CHANGED.into());
                }
                if let Some(reason) = status.blocker {
                    return Err(reason);
                }
                let copy = entry.staged.as_ref().ok_or(INVALID)?;
                let mut candidate = copy.candidate(plan, self.check_provider(&doc, plan)?)?;
                install(self, &mut candidate, plan, &entry.files)?;
                changed = Some((candidate.id.clone(), candidate.revision));
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                attachments = std::mem::take(&mut entry.files);
                entry.phase = Phase::Active;
                entry.staged = None;
                entry.revision = candidate.revision;
                doc.assistants.push(candidate);
                entry
            }
            Request::PrepareReturn { files, .. }
            | Request::Release {
                files,
                confirm_read_only: true,
                ..
            } if !source && matches!(phase, Phase::Staged | Phase::Active) => {
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                entry.files.clear();
                if phase == Phase::Active {
                    let id = entry.plan.target_id();
                    let a = find(&doc, &local, &id)?;
                    snapshot::check_drain(self, a)?;
                    let copy = snapshot::Copy::capture(self, a, paired)?;
                    entry.files = files::capture(self, a, &files, &status.assets)?;
                    entry.digest = digest(&copy)?;
                    (entry.revision, entry.paused) = lock(&mut doc, &id, &copy)?;
                    changed = Some((id, entry.revision));
                }
                entry.phase = Phase::Released;
                entry.staged = None;
                entry
            }
            Request::CheckReturn {
                preview: released, ..
            }
            | Request::Restore {
                released,
                confirm_restore: true,
                ..
            } if source && phase == Phase::Frozen => {
                let claim = if checking.is_some() {
                    authority.check_preview(&doc, released)?
                } else {
                    let uses_inbox = released.count > 0;
                    let claim = authority.check(&doc, released, Phase::Released)?;
                    if uses_inbox {
                        replacing_inbox = Some(pieces::framed_document_size(&doc)?);
                    }
                    claim
                };
                let mut entry = records.remove(initial.ok_or(CHANGED)?);
                if entry.plan != claim.plan {
                    return Err(MISMATCH.into());
                }
                let a = doc
                    .assistants
                    .iter_mut()
                    .find(|a| a.id == route.source_assistant_id && a.host_id == local)
                    .ok_or(CHANGED)?;
                if a.archived_at.is_none()
                    || !a.paused
                    || a.revision != entry.revision
                    || digest(&snapshot::Copy::capture(self, a, paired)?)?
                        != *entry.folded.as_ref().unwrap_or(&entry.plan.digest)
                {
                    return Err(INVALID.into());
                }
                match claim.copy {
                    Some(copy) if claim.revision > 1 => {
                        copy.restore(a, paired, entry.folded.is_some())?
                    }
                    None if entry.folded.is_none()
                        && claim.revision == 0
                        && claim.digest == entry.plan.digest => {}
                    _ => return Err(INVALID.into()),
                }
                a.archived_at = None;
                install(self, a, &entry.plan, &claim.files)?;
                if paired && claim.revision > 0 {
                    let assets: Vec<_> = claim.files.iter().map(|f| &f.asset).collect();
                    entry.restored = Some(Restoration {
                        release: digest(&(&entry.plan, claim.revision, &claim.digest, assets))?,
                        history: snapshot::Copy::portable_history(a)?,
                    });
                }
                attachments = claim.files;
                a.paused = entry.paused || claim.paused;
                a.revision = next(a.revision)?;
                changed = Some((a.id.clone(), a.revision));
                doc.extra.remove(&authority.inbox);
                entry.folded = None;
                entry.phase = Phase::Restored;
                entry.revision = a.revision;
                entry
            }
            _ => {
                return Err(
                    "Review both machines and explicitly confirm this step before continuing."
                        .into(),
                );
            }
        };
        if append
            && records.iter().any(|e| {
                e.plan.attempt == checkpoint.plan.attempt
                    || (source
                        && e.plan.route.source_assistant_id == route.source_assistant_id
                        && matches!(e.phase, Phase::Offered | Phase::Frozen))
            })
        {
            return Err(CHANGED.into());
        }
        if let Some((manifest, reserved)) = checking {
            records.push(checkpoint);
            doc.extra.insert(
                KEY.into(),
                serde_json::to_value(records).map_err(|_| INVALID)?,
            );
            if pieces::check_commit(&doc, Some(reserved))? > reserved {
                return Err("The return would outgrow its reserved space. Keep Alfred on its current machine.".into());
            }
            authority.identity.commit(peer, &mut || {
                files::write(
                    self,
                    &route.source_assistant_id,
                    &attachments,
                    files::Install::CheckReturn,
                )
            })?;
            status.accepted_return = Some(authority.accept_return(&manifest));
            return Ok(status);
        }
        let mut report = self.report(&doc, authority, Some(&checkpoint), output)?;
        if !checkpoint.compacted
            && checkpoint.folded.is_none()
            && report.proof.is_none()
            && matches!(
                checkpoint.phase,
                Phase::Offered | Phase::Frozen | Phase::Staged | Phase::Released
            )
        {
            return Err(report.blocker.unwrap_or_else(|| INVALID.into()));
        }
        if let Some(receipt) = release_receipt {
            authority
                .require_acceptance(report.proof.as_ref().ok_or(INVALID)?, receipt.as_deref())?;
        }
        // report() also runs during preflight. Do not sign an activation
        // until the new writer and its attachments have committed.
        let activated =
            paired && !source && phase == Phase::Staged && checkpoint.phase == Phase::Active;
        let restored = checkpoint.restored.clone();
        // Replacing a released visit must not make it the current visit.
        records.insert(cleanup_index.unwrap_or(records.len()), checkpoint);
        doc.extra.insert(
            KEY.into(),
            serde_json::to_value(&records).map_err(|_| INVALID)?,
        );
        pieces::check_commit(&doc, replacing_inbox)?;
        if output.preview {
            status.proof = report.proof;
            return Ok(status);
        }
        // Publish only after all preflight checks. Revocation cannot interleave
        // between the first attachment write and the durable ownership change.
        authority.identity.commit(peer, &mut || {
            if !attachments.is_empty() {
                let (id, _) = changed.as_ref().ok_or(INVALID)?;
                files::write(self, id, &attachments, files::Install::Publish)?;
            }
            self.store().save_personal(&doc)
        })?;
        if activated {
            report.proof = Some(
                records
                    .last()
                    .ok_or(INVALID)?
                    .plan
                    .active_receipt(authority)?,
            );
        }
        if let Some(restored) = restored {
            report.proof = Some(restored.proof(authority)?);
        }
        if let Some((id, revision)) = changed {
            self.emit_personal_changed(&id, revision);
            self.personal_wake.notify_one();
        }
        Ok(report)
    }

    fn report(
        &self,
        doc: &PersonalDocument,
        authority: &Authority,
        entry: Option<&Checkpoint>,
        mut page: pieces::Page,
    ) -> Result<Report> {
        let route = &authority.route;
        let phase = entry.map_or(Phase::Ready, |e| e.phase);
        let source = authority.role == Role::Source;
        let (received_batch, received) = pieces::progress(doc, &authority.inbox);
        let mut report = Report {
            assets: vec![],
            selected_files: match entry {
                Some(e) if e.phase == Phase::Released => {
                    e.files.iter().map(|b| b.asset.clone()).collect()
                }
                Some(e)
                    if matches!(
                        e.phase,
                        Phase::Offered | Phase::Staged | Phase::Frozen | Phase::Active
                    ) =>
                {
                    e.plan.assets.clone()
                }
                _ => vec![],
            },
            jobs: entry.map(|e| e.plan.jobs.clone()).unwrap_or_default(),
            bindings: vec![],
            folder: None,
            verified_files: 0,
            received_batch,
            received,
            role: authority.role,
            approval: Approval {
                route: route.clone(),
                phase,
                attempt: entry.map(|e| e.plan.attempt.clone()).unwrap_or_default(),
                revision: entry.map_or(0, |e| e.revision),
                digest: entry.map(|e| e.digest.clone()).unwrap_or_default(),
            },
            target_id: entry.map(|e| e.plan.target_id()),
            provider: None,
            summary: entry.map(|e| e.plan.summary.clone()),
            local_artifacts: 0,
            blocker: None,
            proof: None,
            ready: None,
            accepted_return: None,
        };
        let mut send = None;
        if !source && matches!(phase, Phase::Ready | Phase::Released | Phase::Staged) {
            match self.move_provider(doc, route) {
                Ok((profile, revision)) => {
                    report.provider = Some(profile.display_name.clone());
                    let provider_digest = digest(&profile)?;
                    if phase == Phase::Staged {
                        if let Err(why) = self.check_provider(doc, &entry.ok_or(INVALID)?.plan) {
                            report.blocker = Some(why);
                        }
                    } else {
                        if phase == Phase::Ready {
                            report.approval.revision = revision;
                            report.approval.digest = provider_digest.clone();
                        }
                        report.ready = Some(authority.sign(
                            Claim {
                                plan: Plan {
                                    paired: self.supports_agent_locations(),
                                    route: route.clone(),
                                    attempt: String::new(),
                                    source_revision: 0,
                                    source_paused: false,
                                    assets: vec![],
                                    jobs: vec![],
                                    provider_revision: revision,
                                    provider_digest: provider_digest.clone(),
                                    digest: String::new(),
                                    summary: Summary::default(),
                                },
                                phase: Phase::Ready,
                                revision,
                                digest: provider_digest,
                                copy: None,
                                files: vec![],
                                paused: false,
                            },
                            pieces::Page::default(),
                        )?);
                    }
                }
                Err(why) => report.blocker = Some(why),
            }
        }
        if let Some(checkpoint) = entry.filter(|e| e.folded.is_some()) {
            if !source || phase != Phase::Frozen || !self.supports_agent_locations() {
                return Err(INVALID.into());
            }
            let a = find(doc, &route.source_host_id, &route.source_assistant_id)?;
            if !a.paused
                || a.archived_at.is_none()
                || a.revision != checkpoint.revision
                || Some(digest(&snapshot::Copy::capture(self, a, true)?)?) != checkpoint.folded
            {
                return Err(INVALID.into());
            }
            // No new freeze proof. This copy can only receive a full return.
            return Ok(report);
        }
        if entry.is_some_and(|e| e.compacted) {
            if phase != Phase::Released || source || !self.supports_agent_locations() {
                return Err(INVALID.into());
            }
            return Ok(report);
        }
        if source
            || phase == Phase::Active
            || (phase == Phase::Released && report.approval.revision > 0)
        {
            let id = if source {
                &route.source_assistant_id
            } else {
                report.target_id.as_ref().ok_or(INVALID)?
            };
            let a = find(doc, &self.local_host_id()?, id)?;
            let locked = matches!(phase, Phase::Frozen | Phase::Released);
            if locked
                && (!a.paused || a.archived_at.is_none() || a.revision != report.approval.revision)
            {
                return Err(INVALID.into());
            }
            if !locked {
                report.blocker = snapshot::check_drain(self, a).err();
            }
            report.approval.revision = a.revision;
            report.local_artifacts = snapshot::local_artifacts(a);
            let history = receipts(a)?;
            report.verified_files = history.files.len();
            if !locked && report.blocker.is_none() {
                let returning = (!source).then_some(report.approval.attempt.as_str());
                report.assets = files::list(self, a, &history.files, returning);
            }
            if source && !locked {
                report.jobs = schedules::eligible(a);
            }
            report.bindings = history.bindings;
            if !source {
                report.folder = a.allowed_folders.first().cloned();
            }
            if !source && phase == Phase::Active {
                report.provider = a.profile.as_ref().map(|p| p.display_name.clone());
            }
            // A released copy must stay readable even if the provider for
            // a future import was removed. Never sign a partial return.
            if locked || report.blocker.is_none() {
                match snapshot::Copy::capture(self, a, self.supports_agent_locations()) {
                    Err(why) if locked => return Err(why),
                    Err(why) => report.blocker = Some(why),
                    Ok(copy) => {
                        report.summary = Some(copy.summary());
                        report.approval.digest = digest(&copy)?;
                        if (locked || phase == Phase::Offered)
                            && entry.is_none_or(|e| {
                                e.digest != report.approval.digest || e.revision != a.revision
                            })
                        {
                            if locked {
                                return Err(INVALID.into());
                            }
                            report.blocker = Some(
                                "The original changed. Discard this copy and preview again.".into(),
                            );
                        } else if matches!(phase, Phase::Offered | Phase::Released) {
                            send = Some(copy);
                        }
                    }
                }
            }
        }
        if let Some(entry) = entry {
            if phase == Phase::Staged {
                if let Err(reason) = entry.verify_stage() {
                    report.blocker = Some(reason);
                } else {
                    report.verified_files = entry.files.len();
                }
                if report.blocker.is_some() {
                    return Ok(report);
                }
            }
            if matches!(phase, Phase::Frozen | Phase::Staged | Phase::Released)
                || (phase == Phase::Offered && send.is_some())
            {
                if phase == Phase::Released {
                    page.generation = entry.returning.as_ref().map_or(0, |saved| saved.generation);
                }
                report.proof = Some(authority.sign(
                    Claim {
                        plan: entry.plan.clone(),
                        phase,
                        revision: entry.revision,
                        digest: entry.digest.clone(),
                        copy: send,
                        paused: entry.paused,
                        files: if matches!(phase, Phase::Offered | Phase::Released) {
                            entry.files.clone()
                        } else {
                            vec![]
                        },
                    },
                    page,
                )?);
            }
        }
        Ok(report)
    }
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AlfredTransferRequest(redacted)")
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn annotate(doc: &mut PersonalDocument) -> Result<()> {
    for a in &mut doc.assistants {
        a.extra.remove("ownerTransfer");
    }
    for entry in read::<Transition>(doc)? {
        let route = &entry.plan.route;
        let target = entry.plan.target_id();
        let (id, host, peer) = match entry.phase {
            Phase::Frozen | Phase::Restored => (
                &route.source_assistant_id,
                &route.destination_host_id,
                &target,
            ),
            Phase::Active | Phase::Released if entry.revision > 0 => {
                (&target, &route.source_host_id, &route.source_assistant_id)
            }
            _ => continue,
        };
        if let Some(a) = doc.assistants.iter_mut().find(|a| a.id == *id) {
            a.extra.insert("ownerTransfer".into(),serde_json::json!({
                "phase":entry.phase,"attempt":entry.plan.attempt,"peer":{"hostId":host,"assistantId":peer}
            }));
        }
    }
    Ok(())
}
