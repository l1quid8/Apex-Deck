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
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn progress(doc: &PersonalDocument) -> (Option<String>, usize) {
    let state = doc.extra.get(INBOX);
    let key = state.and_then(|s| s["batch"].as_str()).map(String::from);
    let count = state
        .and_then(|s| s["parts"].as_array())
        .map_or(0, Vec::len);
    (key, count)
}

impl Authority {
    pub(super) fn sign(&self, claim: Claim, index: Option<usize>) -> Result<Proof> {
        let mut body = serde_json::to_string(&claim).map_err(|_| INVALID)?;
        let mut part = None;
        let mut count = 0;
        if body.len() > self.max_packet / 3
            && matches!(claim.phase, Phase::Offered | Phase::Released)
        {
            let bytes = body.as_bytes();
            let size = (self.max_packet / 3).max(1);
            let hashes = bytes.chunks(size).map(hash).collect::<Vec<_>>();
            count = hashes.len();
            if let Some(index) = index {
                part = Some(STANDARD.encode(bytes.chunks(size).nth(index).ok_or(CHANGED)?));
            }
            body = serde_json::to_string(&Manifest {
                route: claim.plan.route,
                attempt: claim.plan.attempt,
                phase: claim.phase,
                hashes,
            })
            .map_err(|_| INVALID)?;
        }
        let proof = Proof {
            signature: self.identity.sign(&signed(&body)),
            body,
            count,
            part,
        };
        if serde_json::to_vec(&proof).map_err(|_| INVALID)?.len() > self.max_packet {
            return Err(
                "The manifest exceeds the paired connection limit. Choose fewer attachments."
                    .into(),
            );
        }
        Ok(proof)
    }

    fn signed_manifest(&self, proof: &Proof, phase: Phase) -> Result<Manifest> {
        if !self
            .identity
            .verify_peer(&signed(&proof.body), &proof.signature)
        {
            return Err(MISMATCH.into());
        }
        let manifest: Manifest = serde_json::from_str(&proof.body).map_err(|_| INVALID)?;
        if manifest.route != self.route
            || manifest.phase != phase
            || manifest.hashes.is_empty()
            || proof.count != manifest.hashes.len()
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
        let manifest = self.signed_manifest(proof, phase)?;
        if expect.is_some_and(|id| id != manifest.attempt) {
            return Err(MISMATCH.into());
        }
        let encoded = proof.part.as_ref().ok_or(INVALID)?;
        let data = STANDARD.decode(encoded).map_err(|_| INVALID)?;
        if manifest.hashes.get(index) != Some(&hash(&data)) {
            return Err(INVALID.into());
        }
        let batch = proof.body.clone();
        let (previous, count) = progress(doc);
        if index == 0 && previous.as_ref() != Some(&batch) {
            doc.extra
                .insert(INBOX.into(), serde_json::json!({"batch":batch,"parts":[]}));
        } else if previous.as_ref() != Some(&batch) || index != count {
            return Err(CHANGED.into());
        }
        doc.extra.get_mut(INBOX).ok_or(INVALID)?["parts"]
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
        let claim: Claim = if proof.count == 0 {
            if !self
                .identity
                .verify_peer(&signed(&proof.body), &proof.signature)
            {
                return Err(MISMATCH.into());
            }
            serde_json::from_str(&proof.body).map_err(|_| INVALID)?
        } else {
            let manifest = self.signed_manifest(&proof, phase)?;
            let (previous, count) = progress(doc);
            if previous != Some(proof.body.clone()) || count != manifest.hashes.len() {
                return Err("The copy is incomplete. Resume the verified transfer.".into());
            }
            let parts = doc.extra[INBOX]["parts"].as_array().ok_or(INVALID)?;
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
