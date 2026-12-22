//! Records which reviewer the person asked about a particular pull request diff.
//! The request ID is also the room's durable client message ID. A retry after
//! a restart therefore uses the same room, prompt and targeted delivery.
use crate::authority_file::VersionedDocument;
use crate::thread_git::{marker, Marker};
use apex_core::{Message, ParticipantConfig, Speaker};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ReviewKey {
    pub project: String,
    pub repository: String,
    pub number: u64,
    pub base_head: String,
    pub head: String,
    pub reviewer_id: String,
    #[serde(default)]
    pub body_hash: String,
}

fn default_true() -> bool {
    true
}

impl ReviewKey {
    fn shares_dedicated_room(&self, other: &Self) -> bool {
        self.project == other.project
            && self.repository == other.repository
            && self.number == other.number
            && self.reviewer_id == other.reviewer_id
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ReviewStatus {
    Preparing,
    // Older reservations did not distinguish a pending room creation from a
    // post that may already have reached its room.
    #[serde(alias = "reserved")]
    Dispatching,
    Requested,
    Passed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ReviewRequest {
    pub key: ReviewKey,
    pub room_id: String,
    pub client_id: String,
    pub participant: String,
    pub reviewer_name: String,
    pub status: ReviewStatus,
    pub dedicated: bool,
    pub focus: String,
    #[serde(default = "default_true")]
    pub can_pass_review: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewSummary {
    room_id: String,
    reviewer_name: String,
    status: ReviewStatus,
}

impl ReviewRequest {
    pub(crate) fn summary(&self) -> Option<ReviewSummary> {
        matches!(self.status, ReviewStatus::Requested | ReviewStatus::Passed).then(|| {
            ReviewSummary {
                room_id: self.room_id.clone(),
                reviewer_name: self.reviewer_name.clone(),
                status: self.status,
            }
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Document {
    version: u32,
    requests: Vec<ReviewRequest>,
}
impl VersionedDocument for Document {}

pub(crate) struct ReviewLedger {
    path: PathBuf,
    gate: Mutex<()>,
}

fn new_id(prefix: &str) -> Result<String, String> {
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not create the review ID")?;
    let suffix: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{prefix}{suffix}"))
}

type QueueReviews = HashMap<(u64, String, String), Vec<ReviewSummary>>;

impl ReviewLedger {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            path: data.join("triage-reviews-v1.json"),
            gate: Mutex::new(()),
        }
    }

    fn read(&self) -> Result<Document, String> {
        Ok(Document::read_optional(&self.path)
            .map_err(|e| format!("Could not read review requests: {e}"))?
            .unwrap_or_else(|| Document {
                version: 1,
                requests: Vec::new(),
            }))
    }

    fn save(&self, document: &Document) -> Result<(), String> {
        document
            .write_to(&self.path)
            .map_err(|e| format!("Could not save review request: {e}"))
    }

    pub(crate) fn get(&self, key: &ReviewKey) -> Result<Option<ReviewRequest>, String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        Ok(self.read()?.requests.into_iter().find(|r| &r.key == key))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reserve(
        &self,
        key: ReviewKey,
        linked_room: Option<&str>,
        participant: &str,
        reviewer_name: &str,
        focus: &str,
        can_pass_review: bool,
        deleted_rooms: &HashSet<String>,
    ) -> Result<ReviewRequest, String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        let mut doc = self.read()?;
        let prior_index = doc.requests.iter().position(|r| r.key == key);
        if let Some(index) = prior_index {
            let prior = &doc.requests[index];
            if !deleted_rooms.contains(&prior.room_id) {
                return Ok(prior.clone());
            }
            if !prior.dedicated || prior.status != ReviewStatus::Preparing {
                return Err("The review thread was deleted after dispatch began. Choose a different reviewer for this commit.".into());
            }
        }
        let room_id = match linked_room {
            Some(room) => room.to_owned(),
            None => match doc.requests.iter().rev().find(|r| {
                r.dedicated
                    && r.key.shares_dedicated_room(&key)
                    && !deleted_rooms.contains(&r.room_id)
            }) {
                Some(prior) => prior.room_id.clone(),
                None => new_id("review-room-")?,
            },
        };
        if let Some(index) = prior_index {
            doc.requests[index].room_id = room_id;
            self.save(&doc)?;
            return Ok(doc.requests[index].clone());
        }
        let request = ReviewRequest {
            key,
            room_id,
            dedicated: linked_room.is_none(),
            client_id: new_id("triage-review-")?,
            participant: participant.into(),
            reviewer_name: reviewer_name.into(),
            focus: focus.trim().into(),
            status: ReviewStatus::Preparing,
            can_pass_review,
        };
        doc.requests.push(request.clone());
        self.save(&doc)?;
        Ok(request)
    }

    /// From here on a retry must use this same room, even if the host dies
    /// between the room committing its delivery and our acknowledgement.
    pub(crate) fn begin_delivery(&self, client_id: &str) -> Result<(), String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        let mut doc = self.read()?;
        let request = doc
            .requests
            .iter_mut()
            .find(|r| r.client_id == client_id)
            .ok_or("This review request does not exist.")?;
        if request.status == ReviewStatus::Preparing {
            request.status = ReviewStatus::Dispatching;
            self.save(&doc)?;
        }
        Ok(())
    }

    /// Room acceptance can race the first agent reply. A late acceptance
    /// acknowledgement may only promote a reservation, never undo a receipt.
    pub(crate) fn accepted(&self, client_id: &str) -> Result<ReviewRequest, String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        let mut doc = self.read()?;
        let request = doc
            .requests
            .iter_mut()
            .find(|r| r.client_id == client_id)
            .ok_or("This review request does not exist.")?;
        if matches!(
            request.status,
            ReviewStatus::Requested | ReviewStatus::Passed
        ) {
            return Ok(request.clone());
        }
        request.status = ReviewStatus::Requested;
        // The accepted room transcript now owns the prompt. Only unfinished
        // reservations need to retain a copy for a retry.
        request.focus.clear();
        let result = request.clone();
        self.save(&doc)?;
        Ok(result)
    }

    /// Called with a committed message produced by a live room turn.
    pub(crate) fn record_reply(
        &self,
        room: &str,
        message: &Message,
        by: &ParticipantConfig,
    ) -> Result<(), String> {
        let Speaker::Bot(speaker) = &message.speaker else {
            return Ok(());
        };
        if speaker != &by.id {
            return Ok(());
        }
        let Some(client_id) = message
            .reply_to_client_message_id
            .as_deref()
            .filter(|id| id.starts_with("triage-review-"))
        else {
            return Ok(());
        };
        // Review requests name a full commit id; short ids count only in the thread workflow.
        let Some((Marker::ReviewPassed, sha)) = marker(&message.text).filter(|(_, sha)| sha.len() == 40) else {
            return Ok(());
        };
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        let mut doc = self.read()?;
        if let Some(request) = doc.requests.iter_mut().find(|r| {
            r.client_id == client_id
                && r.room_id == room
                && r.participant == speaker.as_str()
                && r.key.head == sha
                && r.can_pass_review
                && matches!(
                    r.status,
                    ReviewStatus::Dispatching | ReviewStatus::Requested
                )
                && r.key.reviewer_id
                    == crate::triage_review_dispatch::option_id((!r.dedicated).then_some(room), by)
        }) {
            request.status = ReviewStatus::Passed;
            request.focus.clear();
            self.save(&doc)?;
        }
        Ok(())
    }

    pub(crate) fn passed_linked(
        &self,
        client_id: &str,
        room: &str,
    ) -> Result<Option<ReviewRequest>, String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        Ok(self.read()?.requests.into_iter().find(|r| {
            r.client_id == client_id
                && r.room_id == room
                && !r.dedicated
                && r.status == ReviewStatus::Passed
        }))
    }

    pub(crate) fn for_project(
        &self,
        project: &str,
        repository: &str,
    ) -> Result<QueueReviews, String> {
        let _guard = self.gate.lock().map_err(|e| e.to_string())?;
        let mut reviews = QueueReviews::new();
        for request in self.read()?.requests {
            if request.key.project == project
                && request.key.repository.eq_ignore_ascii_case(repository)
            {
                if let Some(summary) = request.summary() {
                    let list = reviews
                        .entry((request.key.number, request.key.base_head, request.key.head))
                        .or_default();
                    if let Some(existing) = list.iter_mut().find(|item| {
                        item.room_id == summary.room_id
                            && item.reviewer_name == summary.reviewer_name
                    }) {
                        if summary.status == ReviewStatus::Passed {
                            existing.status = ReviewStatus::Passed;
                        }
                    } else {
                        list.push(summary);
                    }
                }
            }
        }
        Ok(reviews)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::ParticipantId;
    use std::sync::{Arc, Barrier};

    fn reviewer(model: &str) -> ParticipantConfig {
        serde_json::from_value(serde_json::json!({
            "id": "reviewer", "display_name": "Reviewer",
            "backend": {"kind":"agent","tool":"codex","model": model}
        }))
        .unwrap()
    }

    fn key() -> ReviewKey {
        ReviewKey {
            project: "/workspace".into(),
            repository: "owner/project".into(),
            number: 12,
            base_head: "a".repeat(40),
            head: "b".repeat(40),
            reviewer_id: crate::triage_review_dispatch::option_id(None, &reviewer("one")),
            body_hash: String::new(),
        }
    }

    fn reserve(ledger: &ReviewLedger, key: ReviewKey, room: Option<&str>) -> ReviewRequest {
        ledger
            .reserve(
                key,
                room,
                "reviewer",
                "Reviewer",
                "check retries",
                true,
                &HashSet::new(),
            )
            .unwrap()
    }

    fn reply(request: &ReviewRequest) -> Message {
        Message {
            seq: 7,
            origin_seq: None,
            origin: None,
            at: None,
            client_message_id: None,
            reply_to_client_message_id: Some(request.client_id.clone()),
            late_reply_from: None, model: None,
            servers: Vec::new(),
            skills: Vec::new(),
            dropped_skills: Vec::new(),
            speaker: Speaker::Bot(ParticipantId::new(&request.participant)),
            text: format!("Reviewed retries.\nDeck review passed {}", request.key.head),
        }
    }

    #[test]
    fn overlapping_reservations_share_the_delivery_and_retry_uses_its_original_prompt() {
        let folder = tempfile::tempdir().unwrap();
        let store = Arc::new(ReviewLedger::new(folder.path()));
        let start = Arc::new(Barrier::new(2));
        let threads = (0..2)
            .map(|_| {
                let store = store.clone();
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    reserve(&store, key(), None)
                })
            })
            .collect::<Vec<_>>();
        let requests = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(requests[0], requests[1]);
        assert!(requests[0].summary().is_none());
        drop(store);
        let reopened = ReviewLedger::new(folder.path());
        let retry = reopened
            .reserve(
                key(),
                Some("other-room"),
                "changed",
                "Different",
                "other focus",
                true,
                &HashSet::new(),
            )
            .unwrap();
        assert_eq!(retry, requests[0]);
        assert_eq!(
            reopened.accepted(&retry.client_id).unwrap().status,
            ReviewStatus::Requested
        );
        assert_eq!(
            reserve(&reopened, key(), None).status,
            ReviewStatus::Requested
        );
    }

    #[test]
    fn only_dedicated_rooms_for_the_same_pull_and_reviewer_are_reused() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let linked = reserve(&ledger, key(), Some("builder-thread"));
        let changed = ReviewKey {
            head: "c".repeat(40),
            ..key()
        };
        let dedicated = reserve(&ledger, changed, None);
        assert_ne!(dedicated.room_id, linked.room_id);
        let new_base = ReviewKey {
            base_head: "d".repeat(40),
            ..key()
        };
        let reopened = ReviewLedger::new(folder.path());
        let next = reserve(&reopened, new_base, None);
        assert_eq!(next.room_id, dedicated.room_id);
        assert_ne!(next.client_id, dedicated.client_id);
        for different in [
            ReviewKey {
                reviewer_id: "profile:two".into(),
                ..key()
            },
            ReviewKey {
                project: "/other".into(),
                ..key()
            },
            ReviewKey {
                repository: "other/project".into(),
                ..key()
            },
            ReviewKey {
                number: 13,
                ..key()
            },
        ] {
            assert_ne!(
                reserve(&reopened, different, None).room_id,
                dedicated.room_id
            );
        }
    }

    #[test]
    fn only_the_selected_reviewers_reply_for_the_exact_request_and_commit_counts() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let old = reserve(&ledger, key(), None);
        let current = reserve(
            &ledger,
            ReviewKey {
                base_head: "c".repeat(40),
                ..key()
            },
            None,
        );
        assert_eq!(current.room_id, old.room_id);
        ledger.begin_delivery(&old.client_id).unwrap();
        ledger.begin_delivery(&current.client_id).unwrap();
        let good = reply(&current);
        let config = reviewer("one");
        ledger
            .record_reply("unrelated-room", &good, &config)
            .unwrap();
        ledger
            .record_reply(&current.room_id, &good, &reviewer("different-model"))
            .unwrap();
        for bad in [
            Message {
                speaker: Speaker::Human,
                ..good.clone()
            },
            Message {
                speaker: Speaker::Bot(ParticipantId::new("builder")),
                ..good.clone()
            },
            Message {
                reply_to_client_message_id: None,
                ..good.clone()
            },
            Message {
                reply_to_client_message_id: Some("triage-review-other".into()),
                ..good.clone()
            },
            Message {
                text: format!("Deck review passed {}", "d".repeat(40)),
                ..good.clone()
            },
            Message {
                text: format!("Deck built {}", current.key.head),
                ..good.clone()
            },
            Message {
                text: format!("{}\nStill investigating.", good.text),
                ..good.clone()
            },
        ] {
            ledger
                .record_reply(&current.room_id, &bad, &config)
                .unwrap();
        }
        assert!(ledger
            .for_project("/workspace", "owner/project")
            .unwrap()
            .is_empty());
        // The base advanced with the same head SHA and reviewer. A late receipt
        // is proof for the original diff only, even within the reused room.
        ledger
            .record_reply(&old.room_id, &reply(&old), &config)
            .unwrap();
        assert_eq!(
            ledger.accepted(&old.client_id).unwrap().status,
            ReviewStatus::Passed
        );
        assert_eq!(
            ledger.accepted(&current.client_id).unwrap().status,
            ReviewStatus::Requested
        );
        let reopened = ReviewLedger::new(folder.path());
        let rows = reopened.for_project("/workspace", "owner/project").unwrap();
        let summary = |r: &ReviewRequest| {
            &rows[&(r.key.number, r.key.base_head.clone(), r.key.head.clone())][0]
        };
        assert_eq!(
            serde_json::to_value(summary(&old)).unwrap(),
            serde_json::json!({
                "roomId": old.room_id, "reviewerName": "Reviewer", "status": "passed"
            })
        );
        assert_eq!(summary(&current).status, ReviewStatus::Requested);
        assert!(reopened
            .passed_linked(&old.client_id, &old.room_id)
            .unwrap()
            .is_none());
        assert!(reopened
            .for_project("/elsewhere", "owner/project")
            .unwrap()
            .is_empty());
        assert!(reopened
            .for_project("/workspace", "other/repo")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn linked_lookup_requires_a_passed_request_from_the_same_room() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let by = reviewer("one");
        let room = "linked-review-thread";
        let key = ReviewKey {
            reviewer_id: crate::triage_review_dispatch::option_id(Some(room), &by),
            ..key()
        };
        let request = reserve(&ledger, key, Some(room));
        ledger.accepted(&request.client_id).unwrap();
        assert!(ledger
            .passed_linked(&request.client_id, room)
            .unwrap()
            .is_none());
        ledger.record_reply(room, &reply(&request), &by).unwrap();
        assert!(ledger
            .passed_linked(&request.client_id, "other")
            .unwrap()
            .is_none());
        assert!(ledger
            .passed_linked("unrelated-request", room)
            .unwrap()
            .is_none());
        assert_eq!(
            ledger
                .passed_linked(&request.client_id, room)
                .unwrap()
                .unwrap()
                .status,
            ReviewStatus::Passed
        );
    }

    #[test]
    fn a_broken_existing_document_is_preserved_and_the_reservation_fails() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let path = crate::authority_file::fixture_path(&ledger.path);
        std::fs::write(&path, "incomplete document").unwrap();
        assert!(ledger
            .reserve(key(), None, "r", "Reviewer", "", true, &HashSet::new())
            .is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "incomplete document"
        );
    }

    #[test]
    fn deleted_rooms_are_replaced_only_before_a_post_could_have_been_delivered() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let waiting = reserve(&ledger, key(), None);
        let mut deleted = HashSet::from([waiting.room_id.clone()]);
        let next = |key, rooms: &HashSet<String>| {
            ledger.reserve(key, None, "reviewer", "Reviewer", "changed", true, rooms)
        };
        let replacement = next(key(), &deleted).unwrap();
        assert_ne!(waiting.room_id, replacement.room_id);
        assert_eq!(waiting.client_id, replacement.client_id);
        assert_eq!(waiting.focus, replacement.focus);
        ledger.begin_delivery(&replacement.client_id).unwrap();
        deleted.insert(replacement.room_id.clone());
        assert!(next(key(), &deleted)
            .unwrap_err()
            .contains("after dispatch began"));
        ledger.accepted(&replacement.client_id).unwrap();
        assert!(next(key(), &deleted).is_err());
        let advanced = ReviewKey {
            head: "e".repeat(40),
            ..key()
        };
        let fresh = next(advanced.clone(), &deleted).unwrap();
        assert!(!deleted.contains(&fresh.room_id));
        assert_eq!(next(advanced, &deleted).unwrap(), fresh);
        assert_eq!(
            next(
                ReviewKey {
                    head: "f".repeat(40),
                    ..key()
                },
                &deleted
            )
            .unwrap()
            .room_id,
            fresh.room_id
        );
        assert_eq!(
            serde_json::from_str::<ReviewStatus>(r#""reserved""#).unwrap(),
            ReviewStatus::Dispatching
        );
    }

    #[test]
    fn non_independent_requests_never_pass_and_distinct_instructions_reuse_the_room() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = ReviewLedger::new(folder.path());
        let by = reviewer("one");
        let first = ledger
            .reserve(
                ReviewKey {
                    body_hash: "first".into(),
                    ..key()
                },
                None,
                "reviewer",
                "Reviewer",
                "Fix the failing checks",
                false,
                &HashSet::new(),
            )
            .unwrap();
        ledger.accepted(&first.client_id).unwrap();
        ledger.record_reply(&first.room_id, &reply(&first), &by).unwrap();
        let rows = ledger.for_project("/workspace", "owner/project").unwrap();
        assert_eq!(
            rows[&(first.key.number, first.key.base_head.clone(), first.key.head.clone())][0].status,
            ReviewStatus::Requested
        );
        let second = ledger
            .reserve(
                ReviewKey {
                    body_hash: "second".into(),
                    ..key()
                },
                None,
                "reviewer",
                "Reviewer",
                "Now review the diff",
                true,
                &HashSet::new(),
            )
            .unwrap();
        assert_eq!(second.room_id, first.room_id);
        assert_ne!(second.client_id, first.client_id);
        ledger.accepted(&second.client_id).unwrap();
        ledger.record_reply(&second.room_id, &reply(&second), &by).unwrap();
        let rows = ledger.for_project("/workspace", "OWNER/Project").unwrap();
        let summaries = &rows[&(second.key.number, second.key.base_head, second.key.head)];
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].status, ReviewStatus::Passed);
    }
}
