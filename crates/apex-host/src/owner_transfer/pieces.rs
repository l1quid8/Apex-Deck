use super::{signed, Authority, Claim, Phase, Proof, Result, Route, CHANGED, INVALID, MISMATCH};
use crate::personal::PersonalDocument;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) const INBOX: &str = "alfredTransferPiecesV1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    route: Route,
    phase: Phase,
    attempt: String,
    hashes: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    generation: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

const DESKTOP_FRAME: usize = 1024 * 1024;
const COMMAND_RESERVE: usize = 128 * 1024;
const DOCUMENT_RESERVE: usize = 256 * 1024;
const RETURN_PREVIEW: &str = "preview-return";
const RETURN_ACCEPTED: &str = "accepted-return";
const NO_ROOM: &str = "There isn’t enough room for this copy alongside the saved conversations. Keep Alfred on its current machine and select fewer files.";

fn framed_len(json: &str) -> usize {
    json.len()
        + 2
        + json
            .bytes()
            .filter(|byte| matches!(byte, b'"' | b'\\'))
            .count()
}

pub(super) fn framed_document_size(doc: &PersonalDocument) -> Result<usize> {
    let kept = crate::alfred::update::with_kept(doc);
    let json = serde_json::to_string(kept.as_ref().unwrap_or(doc)).map_err(|_| INVALID)?;
    Ok(framed_len(&json))
}

pub(super) fn document_size(doc: &PersonalDocument) -> Result<usize> {
    check_commit(doc, None)
}

pub(super) fn check_commit(
    doc: &PersonalDocument,
    replacing_inbox: Option<usize>,
) -> Result<usize> {
    let bytes = framed_document_size(doc)?;
    if !replacing_inbox.is_some_and(|prior| bytes <= prior.min(apex_provenance::MAX_BYTES)) {
        require_space(bytes)?;
    }
    Ok(bytes)
}

fn require_space(bytes: usize) -> Result<()> {
    if bytes > apex_provenance::MAX_BYTES - DOCUMENT_RESERVE {
        return Err(NO_ROOM.into());
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
pub(super) struct Page {
    pub index: Option<usize>,
    pub preview: bool,
    pub generation: u64,
}

fn preview(body: &str) -> Vec<u8> {
    signed(&format!("{RETURN_PREVIEW}:{body}"))
}

fn acceptance(body: &str) -> Vec<u8> {
    signed(&format!("{RETURN_ACCEPTED}:{body}"))
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn progress(doc: &PersonalDocument, inbox: &str) -> (Option<String>, usize) {
    let state = doc.extra.get(inbox);
    let key = state.and_then(|s| s["batch"].as_str()).map(String::from);
    let count = state
        .and_then(|s| s["parts"].as_array())
        .map_or(0, Vec::len);
    (key, count)
}

impl Authority {
    pub(super) fn accept_return(&self, body: &str) -> String {
        self.identity.sign(&acceptance(body))
    }

    pub(super) fn require_acceptance(&self, proof: &Proof, receipt: Option<&str>) -> Result<()> {
        if !receipt.is_some_and(|value| self.identity.verify_peer(&acceptance(&proof.body), value))
        {
            return Err(
                "Check the return copy on the original computer before stopping this assistant."
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn sign(&self, claim: Claim, page: Page) -> Result<Proof> {
        // A paired move may be controlled by the receiving desktop. Its
        // attested submission has the smaller frame budget in either direction.
        let desktop = self.role == super::Role::Destination || claim.plan.paired;
        let limit = if desktop {
            self.max_packet.min(DESKTOP_FRAME - COMMAND_RESERVE)
        } else {
            self.max_packet
        };
        let mut body = serde_json::to_string(&claim).map_err(|_| INVALID)?;
        let mut part = None;
        let mut count = 0;
        let mut largest_part = 0;
        if (body.len() > limit / 3 || page.generation > 0)
            && matches!(claim.phase, Phase::Offered | Phase::Released)
        {
            let bytes = body.as_bytes();
            let size = (limit / 3).max(1);
            largest_part = size.min(bytes.len()).div_ceil(3) * 4 + 16;
            let hashes = bytes.chunks(size).map(hash).collect::<Vec<_>>();
            count = hashes.len();
            if let Some(index) = page.index {
                part = Some(STANDARD.encode(bytes.chunks(size).nth(index).ok_or(CHANGED)?));
            }
            body = serde_json::to_string(&Manifest {
                route: claim.plan.route,
                attempt: claim.plan.attempt,
                phase: claim.phase,
                hashes,
                generation: page.generation,
            })
            .map_err(|_| INVALID)?;
        }
        let proof = Proof {
            signature: self.identity.sign(&if page.preview {
                preview(&body)
            } else {
                signed(&body)
            }),
            body,
            count,
            part,
        };
        let json = serde_json::to_string(&proof).map_err(|_| INVALID)?;
        let bytes = if desktop {
            framed_len(&json)
        } else {
            json.len()
        };
        if bytes
            + if proof.part.is_none() {
                largest_part
            } else {
                0
            }
            > limit
        {
            return Err(
                "The manifest exceeds the paired connection limit. Choose fewer attachments."
                    .into(),
            );
        }
        Ok(proof)
    }

    fn signed_manifest(&self, proof: &Proof, phase: Phase, preparing: bool) -> Result<Manifest> {
        let bytes = if preparing {
            preview(&proof.body)
        } else {
            signed(&proof.body)
        };
        if !self.identity.verify_peer(&bytes, &proof.signature) {
            return Err(MISMATCH.into());
        }
        let manifest: Manifest = serde_json::from_str(&proof.body).map_err(|_| INVALID)?;
        if manifest.route != self.route
            || manifest.phase != phase
            || manifest.hashes.is_empty()
            || proof.count != manifest.hashes.len()
            || (preparing && (phase != Phase::Released || manifest.generation == 0))
        {
            return Err(MISMATCH.into());
        }
        Ok(manifest)
    }

    pub(super) fn receive(
        &self,
        doc: &mut PersonalDocument,
        proof: &Proof,
        index: usize,
        expect: Option<&str>,
    ) -> Result<()> {
        let phase = if expect.is_some() {
            Phase::Released
        } else {
            Phase::Offered
        };
        let manifest = self
            .signed_manifest(proof, phase, false)
            .or_else(|_| self.signed_manifest(proof, phase, true))?;
        if expect.is_some_and(|id| id != manifest.attempt) {
            return Err(MISMATCH.into());
        }
        let encoded = proof.part.as_ref().ok_or(INVALID)?;
        let data = STANDARD.decode(encoded).map_err(|_| INVALID)?;
        if manifest.hashes.get(index) != Some(&hash(&data)) {
            return Err(INVALID.into());
        }
        let batch = proof.body.clone();
        let (previous, count) = progress(doc, &self.inbox);
        if index == 0 && previous.as_ref() != Some(&batch) {
            if expect.is_some() {
                if let Some(old) = previous.as_deref() {
                    let old: Manifest = serde_json::from_str(old).map_err(|_| INVALID)?;
                    if old.attempt == manifest.attempt
                        && old.generation > 0
                        && old.generation >= manifest.generation
                    {
                        return Err(CHANGED.into());
                    }
                }
            }
            doc.extra.insert(
                self.inbox.clone(),
                serde_json::json!({"batch":batch,"parts":[]}),
            );
            let projected = (encoded.len() + 8).saturating_mul(manifest.hashes.len());
            require_space(document_size(doc)?.saturating_add(projected))?;
        } else if previous.as_ref() != Some(&batch) || index != count {
            return Err(CHANGED.into());
        }
        doc.extra.get_mut(&self.inbox).ok_or(INVALID)?["parts"]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(serde_json::Value::String(encoded.clone()));
        Ok(())
    }

    pub(super) fn check(
        &self,
        doc: &PersonalDocument,
        proof: Proof,
        phase: Phase,
    ) -> Result<Claim> {
        self.check_copy(doc, proof, phase, false)
    }

    pub(super) fn check_preview(&self, doc: &PersonalDocument, proof: Proof) -> Result<Claim> {
        self.check_copy(doc, proof, Phase::Released, true)
    }

    fn check_copy(
        &self,
        doc: &PersonalDocument,
        proof: Proof,
        phase: Phase,
        preparing: bool,
    ) -> Result<Claim> {
        let claim: Claim = if proof.count == 0 {
            if preparing {
                return Err(MISMATCH.into());
            }
            if !self
                .identity
                .verify_peer(&signed(&proof.body), &proof.signature)
            {
                return Err(MISMATCH.into());
            }
            serde_json::from_str(&proof.body).map_err(|_| INVALID)?
        } else {
            let manifest = self.signed_manifest(&proof, phase, preparing)?;
            let (previous, count) = progress(doc, &self.inbox);
            if previous != Some(proof.body.clone()) || count != manifest.hashes.len() {
                return Err("The copy is incomplete. Resume the verified transfer.".into());
            }
            let parts = doc.extra[&self.inbox]["parts"].as_array().ok_or(INVALID)?;
            let mut bytes = vec![];
            for (part, digest) in parts.iter().zip(&manifest.hashes) {
                let data = STANDARD
                    .decode(part.as_str().ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
                if hash(&data) != *digest {
                    return Err(INVALID.into());
                }
                bytes.extend(data);
            }
            let claim: Claim = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if claim.plan.attempt != manifest.attempt {
                return Err(MISMATCH.into());
            }
            claim
        };
        if claim.plan.route != self.route || claim.phase != phase {
            return Err(MISMATCH.into());
        }
        if let Some(copy) = &claim.copy {
            if !matches!(phase, Phase::Offered | Phase::Released)
                || super::digest(copy)? != claim.digest
            {
                return Err(INVALID.into());
            }
            copy.verify()?;
            super::files::verify(&claim.files)?;
        } else if !claim.files.is_empty() {
            return Err(INVALID.into());
        }
        Ok(claim)
    }
}
