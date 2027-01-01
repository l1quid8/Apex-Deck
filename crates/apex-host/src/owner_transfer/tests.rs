use super::*;
use crate::{
    personal::{EventState, ScheduleStatus},
    HostPaths,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const ID: &str = "asst-1";

#[derive(Default)]
struct TestSigner {
    serial: AtomicUsize,
    deny_on: std::sync::Mutex<usize>,
    issued: std::sync::Mutex<Vec<Vec<u8>>>,
}
struct Link {
    local: Arc<TestSigner>,
    peer: Arc<TestSigner>,
}
impl Identity for Link {
    fn commit(&self, _: Option<&DevicePeer>, save: &mut dyn FnMut() -> Result<()>) -> Result<()> {
        let mut countdown = self.local.deny_on.lock().unwrap();
        if *countdown > 0 {
            *countdown -= 1;
            if *countdown == 0 {
                return Err("Pairing changed at commit".into());
            }
        }
        drop(countdown);
        save()
    }
    fn sign(&self, bytes: &[u8]) -> String {
        assert!(bytes.starts_with(DOMAIN));
        let mut issued = self.local.issued.lock().unwrap();
        issued.push(bytes.to_vec());
        (issued.len() - 1).to_string()
    }
    fn verify_peer(&self, bytes: &[u8], signature: &str) -> bool {
        let Some(index) = signature.parse::<usize>().ok() else {
            return false;
        };
        self.peer
            .issued
            .lock()
            .unwrap()
            .get(index)
            .is_some_and(|packet| packet.as_slice() == bytes)
    }
    fn attempt(&self) -> Result<String> {
        Ok(format!(
            "{:032x}",
            self.local.serial.fetch_add(1, Ordering::Relaxed)
        ))
    }
}

struct Pair {
    home: Arc<tempfile::TempDir>,
    source: Arc<TestSigner>,
    destination: Arc<TestSigner>,
    route: Route,
    max_packet: usize,
    paired: bool,
}
impl Pair {
    fn new() -> Self {
        let pair = Self {
            home: Arc::new(tempfile::tempdir().unwrap()),
            source: Default::default(),
            destination: Default::default(),
            max_packet: 8 * 1024 * 1024,
            paired: false,
            route: Route {
                controller: None,
                source_host_id: "laptop".into(),
                destination_host_id: "server".into(),
                source_endpoint_id: "source-key".into(),
                destination_endpoint_id: "destination-key".into(),
                source_assistant_id: ID.into(),
                profile_assistant_id: ID.into(),
                client_endpoint_id: "paired-client".into(),
            },
        };
        for role in [Role::Source, Role::Destination] {
            let host = pair.boot(role, false);
            assert!(host.personal_transfer(Request::Inspect).is_err());
            let input = json!({"name":"Alfred","style":"Careful","folder":host.data_dir().join("local-work"),
                "profile":{"id":"profile","display_name":"Synthetic provider","access":"full","persona":"PRIVATE_PERSONA",
                "backend":{"kind":"open_ai_compatible","base_url":"http://127.0.0.1:1/v1","model":"synthetic"}}});
            assert_eq!(
                host.personal_create(serde_json::from_value(input).unwrap())
                    .unwrap()
                    .id,
                ID
            );
        }
        pair
    }
    fn boot(&self, role: Role, enabled: bool) -> Arc<Host> {
        let (name, local, peer) = match role {
            Role::Source => (
                self.route.source_host_id.as_str(),
                &self.source,
                &self.destination,
            ),
            Role::Destination => (
                self.route.destination_host_id.as_str(),
                &self.destination,
                &self.source,
            ),
        };
        let path = self.home.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("host-id"), name).unwrap();
        let host = Host::new(
            HostPaths {
                data: path,
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        if self.paired && enabled {
            host.enable_agent_locations(
                Arc::new(TrialPair {
                    name: name.to_string(),
                    local: local.clone(),
                    peer: peer.clone(),
                }),
                self.max_packet,
            )
            .unwrap();
        } else if enabled {
            host.enable_owner_transfer(
                role,
                self.route.clone(),
                Arc::new(Link {
                    local: local.clone(),
                    peer: peer.clone(),
                }),
                self.max_packet,
            )
            .unwrap();
        }
        host
    }
    fn local(&self) -> Arc<Host> {
        self.boot(Role::Source, true)
    }
    fn remote(&self) -> Arc<Host> {
        self.boot(Role::Destination, true)
    }
    fn run(&self, role: Role, request: Request) -> Report {
        let host = self.boot(role, true);
        if self.paired {
            let request = match request {
                Request::Inspect => Request::InspectRoute {
                    route: self.route.clone(),
                },
                other => other,
            };
            let remote = match role {
                Role::Source => self.route.controller.is_some(),
                Role::Destination => self.route.controller != Some(Controller::Destination),
            };
            let answer = host
                .transfer_command(
                    request,
                    remote.then(|| host.local_host_id().unwrap()),
                    remote.then(|| device(&self.route.client_endpoint_id)),
                )
                .unwrap();
            serde_json::from_value(answer).unwrap()
        } else {
            host.personal_transfer(request).unwrap()
        }
    }
    fn inspect(&self, role: Role) -> Report {
        self.run(role, Request::Inspect)
    }
    fn offer(&self) -> Report {
        let ready = self.inspect(Role::Destination).ready.unwrap();
        let approval = self.inspect(Role::Source).approval;
        self.run(
            Role::Source,
            Request::Offer {
                files: vec![],
                approval,
                ready,
                confirm_copy: true,
            },
        )
    }
    fn stage(&self) -> Report {
        let offer = self.inspect(Role::Source).proof.unwrap();
        let approval = self.inspect(Role::Destination).approval;
        self.run(Role::Destination, Request::Stage { offer, approval })
    }
    fn freeze(&self) -> Report {
        let staged = self.inspect(Role::Destination).proof.unwrap();
        let approval = self.inspect(Role::Source).approval;
        self.run(
            Role::Source,
            Request::Freeze {
                approval,
                staged,
                confirm_read_only: true,
            },
        )
    }
    fn activate(&self) -> Report {
        let frozen = self.inspect(Role::Source).proof.unwrap();
        let approval = self.inspect(Role::Destination).approval;
        self.run(
            Role::Destination,
            Request::Activate {
                approval,
                frozen,
                confirm_provider: true,
                confirm_new_access: true,
            },
        )
    }
    fn receive_preview(&self, files: &[Asset]) -> Proof {
        let source = self.inspect(Role::Source);
        let target = self.inspect(Role::Destination);
        let read = |index| {
            self.run(
                Role::Destination,
                Request::PrepareReturn {
                    approval: target.approval.clone(),
                    files: files.to_vec(),
                    index,
                },
            )
            .proof
            .unwrap()
        };
        let preview = read(None);
        assert!(preview.count > 0);
        let skip = if source.received_batch.as_ref() == Some(&preview.body) {
            source.received
        } else {
            0
        };
        for index in skip..preview.count {
            let proof = read(Some(index));
            assert_eq!(proof.body, preview.body);
            let request = Request::AcceptPiece {
                approval: source.approval.clone(),
                proof,
                index,
            };
            let command = json!({"cmd":"personal_transfer", "args":{"request":request}});
            let issue = json!({"op":"issue","dataDir":self.home.path(),"command":command});
            let payload = json!({"receipt":{"key":"0".repeat(64),"dataDir":self.home.path(),"command":command}}).to_string();
            let receipt = json!({"payload":payload,"signature":"0".repeat(88)});
            for frame in [
                issue,
                receipt.clone(),
                json!({"cmd":"provenance_execute","args":{"receipt":receipt}}),
            ] {
                assert!(frame.to_string().len() < 1024 * 1024 - 64 * 1024);
            }
            assert_eq!(self.run(Role::Source, request).received, index + 1);
        }
        preview
    }
    fn check_return(&self, preview: Proof) -> String {
        let approval = self.inspect(Role::Source).approval;
        self.run(Role::Source, Request::CheckReturn { approval, preview })
            .accepted_return
            .unwrap()
    }
    fn release_files(&self, files: Vec<Asset>) -> Report {
        let approval = self.inspect(Role::Destination).approval;
        let accepted_return = (approval.phase == Phase::Active)
            .then(|| self.check_return(self.receive_preview(&files)));
        self.run(
            Role::Destination,
            Request::Release {
                files,
                approval,
                accepted_return,
                confirm_read_only: true,
            },
        )
    }
    fn release(&self) -> Report {
        self.release_files(vec![])
    }
    fn restore(&self) -> Report {
        let released = self.inspect(Role::Destination).proof.unwrap();
        let approval = self.inspect(Role::Source).approval;
        self.run(
            Role::Source,
            Request::Restore {
                approval,
                released,
                confirm_restore: true,
            },
        )
    }
}

fn chat(host: &Host, id: &str, request: &str, body: &str) {
    host.personal_send(id, request, body).unwrap();
    host.change_assistant(id, |a| {
        let event = a.events.last_mut().unwrap();
        event.state = EventState::Done;
        let event_id = event.id.clone();
        a.post(
            "assistant",
            "chat",
            format!("Reply to {body}"),
            None,
            Some(event_id),
            personal::now(),
        );
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn interrupted_after_every_commit_only_the_proven_owner_accepts_writes() {
    let pair = Pair::new();
    let host = pair.local();
    assert!(host.owner_transfer_admitted(None));
    assert!(!host.owner_transfer_admitted(Some("paired-client")));
    assert!(pair.remote().owner_transfer_admitted(Some("paired-client")));
    assert!(!pair.remote().owner_transfer_admitted(None));
    assert!(!pair.remote().owner_transfer_admitted(Some("different")));
    chat(&host, ID, "original-request", "first");
    host.personal_memory_add(ID, "PRIVATE_FORGOTTEN").unwrap();
    host.personal_memory_forget(ID, "f-1").unwrap();
    host.personal_memory_add(ID, "PRIVATE_CORRECTED").unwrap();
    host.personal_memory_correct(ID, "f-2", "current memory")
        .unwrap();
    host.change_assistant(ID, |a| {
        a.extra.insert(
            "alwaysApprovalReceipts".into(),
            json!({"key":"PRIVATE_GRANT"}),
        );
        a.push_devices.push(personal::PushDevice {
            token: "PRIVATE_PUSH".into(),
            topic: None,
            added_at: 1,
            receipt: None,
            receipt_expires_at: None,
        });
        a.schedules.push(
            serde_json::from_value(
                json!({"id":"s-1","goal":"Work","argv":["PRIVATE_COMMAND"],"dailyAt":"08:00",
            "nextAt":1,"status":"active","createdAt":1,"paramsHash":"PRIVATE_OPERATION","runs":2}),
            )
            .unwrap(),
        );
        a.counters.schedule = 1;
        Ok(())
    })
    .unwrap();
    let source = host.personal_get(ID).unwrap();
    let report = pair.offer();
    assert!(!report.proof.as_ref().unwrap().body.contains("PRIVATE_"));
    assert!(!report.proof.as_ref().unwrap().body.contains("local-work"));
    let summary = report.summary.unwrap();
    assert_eq!(
        (
            summary.messages,
            summary.corrections,
            summary.deletions,
            summary.occurrences
        ),
        (source.messages.len(), 1, 1, 2)
    );
    let target = pair.stage().target_id.unwrap();
    assert!(pair.remote().personal_get(&target).is_err());
    assert_eq!(host.personal_get(ID).unwrap(), source);
    let frozen = pair.freeze();
    assert!(pair.remote().personal_get(&target).is_err());
    for enabled in [true, false] {
        let stale = pair.boot(Role::Source, enabled);
        let locked = stale.personal_get(ID).unwrap();
        assert!(locked.paused && locked.archived_at.is_some());
        assert!(stale.personal_send(ID, "offline-outbox", "stale").is_err());
        assert!(stale.personal_pause(ID, "old-pause", false).is_err());
        assert!(stale.personal_archive(ID, locked.revision, false).is_err());
        assert!(stale.personal_memory_add(ID, "stale").is_err());
        stale.personal_recover().unwrap();
        stale.personal_tick(personal::now()).unwrap();
        assert_eq!(stale.personal_get(ID).unwrap(), locked);
    }
    let sibling = host
        .personal_create(
            serde_json::from_value(json!({
              "name":"Another assistant","style":"","folder":host.data_dir().join("sibling"),
              "profile":source.profile
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(sibling.id, "asst-2");
    host.personal_memory_add(&sibling.id, "still writable")
        .unwrap();
    let active = pair.activate();
    assert!(active.approval.phase == Phase::Active);
    let replay = Request::Activate {
        approval: active.approval,
        frozen: frozen.proof.unwrap(),
        confirm_provider: true,
        confirm_new_access: true,
    };
    assert!(pair.remote().personal_transfer(replay).is_err());
    let moved = pair.remote().personal_get(&target).unwrap();
    assert!(
        moved.allowed_folders.is_empty()
            && moved.push_devices.is_empty()
            && moved.schedules.is_empty()
    );
    assert!(moved.profile.as_ref().unwrap().access == apex_core::Access::Read);
    assert_eq!(
        moved.policy.as_ref().unwrap().always_ask,
        crate::alfred::policy::EVERY
    );
    assert_eq!(moved.messages, source.messages);
    assert_eq!(moved.counters, source.counters);
    assert_eq!(
        moved
            .facts
            .iter()
            .filter(|f| f.current(personal::now()))
            .count(),
        1
    );
    assert!(moved.facts[0].text.is_empty() && moved.facts[1].text.is_empty());
    assert_eq!(
        pair.remote()
            .personal_send(&target, "original-request", "first")
            .unwrap()
            .event_id,
        "pe-1"
    );
    assert_eq!(
        pair.remote().personal_get(&target).unwrap().messages.len(),
        source.messages.len()
    );
    chat(&pair.remote(), &target, "new-request", "second");
    pair.remote()
        .personal_memory_forget(&target, "f-3")
        .unwrap();
    assert!(pair
        .local()
        .personal_send(ID, "queued", "do not retry")
        .is_err());
    pair.release();
    assert!(pair
        .remote()
        .personal_send(&target, "after", "late")
        .is_err());
    assert!(pair.local().personal_send(ID, "after", "late").is_err());
    pair.restore();
    let local = pair.local();
    let restored = local.personal_get(ID).unwrap();
    assert_eq!(
        local.personal_get(&sibling.id).unwrap().facts[0].text,
        "still writable"
    );
    assert_eq!(restored.messages.len(), source.messages.len() + 2);
    assert_eq!(restored.events.len(), 2);
    assert_eq!(restored.counters.event, 2);
    assert!(restored.facts.iter().all(|f| !f.current(personal::now())));
    assert_eq!(restored.allowed_folders, source.allowed_folders);
    assert_eq!(restored.schedules[0].runs, 2);
    assert_eq!(restored.schedules[0].status, ScheduleStatus::Proposed);
    assert!(restored.schedules[0].paused && restored.schedules[0].decision.is_none());
    assert_eq!(
        local
            .personal_send(ID, "new-request", "second")
            .unwrap()
            .event_id,
        "pe-2"
    );
    assert_eq!(
        local.personal_send(ID, "third", "third").unwrap().event_id,
        "pe-3"
    );
    assert!(pair
        .boot(Role::Destination, false)
        .personal_send(&target, "stale", "late")
        .is_err());
    assert_eq!(pair.remote().personal_list().unwrap().len(), 2);
}

#[tokio::test]
async fn confirmation_identity_attempt_and_stage_are_all_required() {
    let pair = Pair::new();
    let ready = pair.inspect(Role::Destination).ready.unwrap();
    let approval = pair.inspect(Role::Source).approval;
    assert!(pair
        .local()
        .personal_transfer(Request::Offer {
            files: vec![],
            ready: ready.clone(),
            approval: approval.clone(),
            confirm_copy: false
        })
        .is_err());
    let mut wrong = approval.clone();
    wrong.route.destination_host_id = "wrong".into();
    assert!(pair
        .local()
        .personal_transfer(Request::Offer {
            files: vec![],
            ready,
            approval: wrong,
            confirm_copy: true
        })
        .is_err());
    let offer = pair.offer().proof.unwrap();
    let mut altered = offer.clone();
    altered.body.push(' ');
    let approval = pair.inspect(Role::Destination).approval;
    assert!(pair
        .remote()
        .personal_transfer(Request::Stage {
            offer: altered,
            approval
        })
        .is_err());
    let staged = pair.stage();
    let freeze_approval = pair.inspect(Role::Source).approval;
    assert!(pair
        .local()
        .personal_transfer(Request::Freeze {
            approval: freeze_approval,
            staged: staged.proof.unwrap(),
            confirm_read_only: false
        })
        .is_err());
    let frozen = pair.freeze().proof.unwrap();
    for (proof, confirm_provider, confirm_new_access) in [
        (frozen.clone(), false, true),
        (frozen.clone(), true, false),
        (offer.clone(), true, true),
    ] {
        assert!(pair
            .remote()
            .personal_transfer(Request::Activate {
                approval: staged.approval.clone(),
                frozen: proof,
                confirm_provider,
                confirm_new_access
            })
            .is_err());
    }
    let released = pair.release().proof.unwrap();
    pair.restore();
    let approval = pair.inspect(Role::Destination).approval;
    assert!(pair
        .remote()
        .personal_transfer(Request::Stage { offer, approval })
        .is_err());
    pair.offer();
    pair.stage();
    pair.freeze();
    let approval = pair.inspect(Role::Destination).approval;
    assert!(pair
        .remote()
        .personal_transfer(Request::Activate {
            frozen,
            approval,
            confirm_provider: true,
            confirm_new_access: true
        })
        .is_err());
    let approval = pair.inspect(Role::Source).approval;
    assert!(pair
        .local()
        .personal_transfer(Request::Restore {
            released,
            approval,
            confirm_restore: true
        })
        .is_err());
    assert!(pair.local().personal_send(ID, "stale", "late").is_err());
    pair.activate();
}

#[tokio::test]
async fn local_only_undrained_and_changed_records_fail_closed_and_can_be_retried() {
    let pair = Pair::new();
    let host = pair.local();
    host.change_assistant(ID, |a| {
        a.privacy.local_only = true;
        Ok(())
    })
    .unwrap();
    let report = pair.inspect(Role::Source);
    assert!(report.blocker.is_some() && report.proof.is_none());
    let ready = pair.inspect(Role::Destination).ready.unwrap();
    assert!(host
        .personal_transfer(Request::Offer {
            files: vec![],
            ready,
            approval: report.approval,
            confirm_copy: true
        })
        .is_err());
    host.change_assistant(ID, |a| {
        a.privacy.local_only = false;
        a.extra.insert("sendblue".into(), json!({"enabled":true}));
        Ok(())
    })
    .unwrap();
    assert!(pair
        .inspect(Role::Source)
        .blocker
        .unwrap()
        .contains("iMessage"));
    host.change_assistant(ID, |a| {
        a.extra.remove("sendblue");
        Ok(())
    })
    .unwrap();
    pair.offer();
    let staged = pair.stage();
    host.personal_send(ID, "during", "new work").unwrap();
    let changed = pair.inspect(Role::Source);
    assert!(changed.blocker.is_some());
    assert!(host
        .personal_transfer(Request::Freeze {
            approval: changed.approval.clone(),
            staged: staged.proof.unwrap(),
            confirm_read_only: true
        })
        .is_err());
    assert!(host.personal_get(ID).unwrap().archived_at.is_none());
    pair.release();
    pair.run(
        Role::Source,
        Request::Discard {
            approval: changed.approval,
        },
    );
    host.change_assistant(ID, |a| {
        a.events[0].state = EventState::Done;
        Ok(())
    })
    .unwrap();
    pair.offer();
    pair.stage();
    let frozen = pair.freeze();
    pair.remote()
        .personal_memory_add(ID, "template changed")
        .unwrap();
    let blocked = pair.inspect(Role::Destination);
    assert!(blocked.blocker.is_some());
    assert!(blocked.proof.is_none());
    let approval = blocked.approval;
    assert!(pair
        .remote()
        .personal_transfer(Request::Activate {
            approval,
            frozen: frozen.proof.unwrap(),
            confirm_provider: true,
            confirm_new_access: true
        })
        .is_err());
    pair.release();
    pair.restore();
    assert_eq!(
        host.personal_get(ID).unwrap().messages.last().unwrap().text,
        "new work"
    );
}

#[tokio::test]
async fn attached_paths_and_design_payloads_never_enter_the_staged_copy() {
    let pair = Pair::new();
    let source = pair.local();
    chat(
        &source,
        ID,
        "files",
        "photo\n\nAttached image: /PRIVATE_IMAGE.png\nAttached folder: C:\\PRIVATE_FOLDER",
    );
    source.change_assistant(ID,|a|{
        let personal::EventSource::Human{view_context,..}=&mut a.events[0].source else{panic!("missing user event")};
        *view_context=Some(serde_json::from_value(json!({
            "hostId":"laptop","design":{"host":"laptop","cwd":"/PRIVATE_DESIGN","designPath":"page",
                "pageId":"page","dirty":false,"explicitlyAttached":true,"files":{"page":"PRIVATE_CONTENTS"},
                "attachments":{"page":{"name":"PRIVATE_ASSET","sha256":"synthetic"}}}
        })).unwrap());
        Ok(())
    }).unwrap();
    let offered = pair.offer();
    assert_eq!(offered.local_artifacts, 4);
    assert!(!offered.proof.unwrap().body.contains("PRIVATE_"));
    let target = pair.stage().target_id.unwrap();
    pair.freeze();
    pair.activate();
    let moved = pair.remote().personal_get(&target).unwrap();
    assert!(moved
        .messages
        .iter()
        .all(|m| !m.text.contains("Attached image: ")));
    let pending = pair.remote();
    pending
        .personal_send(&target, "waiting", "new question")
        .unwrap();
    let status = pair.inspect(Role::Destination);
    assert!(status.blocker.is_some());
    assert!(pending
        .personal_transfer(Request::Release {
            files: vec![],
            accepted_return: None,
            approval: status.approval,
            confirm_read_only: true
        })
        .is_err());
    assert!(source.personal_send(ID, "old", "old queue").is_err());
    assert!(pending.personal_get(&target).unwrap().archived_at.is_none());
}

#[tokio::test]
async fn only_one_of_two_simultaneous_freeze_and_outbox_writes_can_commit() {
    let pair = Pair::new();
    pair.offer();
    let staged = pair.stage().proof.unwrap();
    let approval = pair.inspect(Role::Source).approval;
    let host = pair.local();
    let started = std::sync::Barrier::new(2);
    let (queued, locked) = std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            started.wait();
            host.personal_send(ID, "outbox", "queued").is_ok()
        });
        let b = scope.spawn(|| {
            started.wait();
            host.personal_transfer(Request::Freeze {
                approval,
                staged,
                confirm_read_only: true,
            })
            .is_ok()
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_ne!(queued, locked);
    let saved = host.personal_get(ID).unwrap();
    assert_eq!(saved.archived_at.is_some(), locked);
    assert_eq!(
        saved.events.iter().any(|e| e.request_id == "outbox"),
        queued
    );
    assert_eq!(pair.remote().personal_list().unwrap().len(), 1);
}

#[tokio::test]
async fn an_admin_undo_or_unconfirmed_operation_keeps_the_source_writable() {
    let pair = Pair::new();
    pair.offer();
    let staged = pair.stage().proof.unwrap();
    let approval = pair.inspect(Role::Source).approval;
    let host = pair.local();
    let held = host.personal_admin.admission.lock().await;
    assert!(host
        .personal_transfer(Request::Freeze {
            approval,
            staged,
            confirm_read_only: true
        })
        .is_err());
    drop(held);
    assert!(host.personal_get(ID).unwrap().archived_at.is_none());
    host.change_assistant(ID, |a| {
        a.admin_receipts.push(
            serde_json::from_value(
                json!({"id":"operation","tool":"synthetic","ok":false,"at":1,"summary":"pending"}),
            )
            .unwrap(),
        );
        Ok(())
    })
    .unwrap();
    assert!(pair
        .inspect(Role::Source)
        .blocker
        .unwrap()
        .contains("no confirmed outcome"));
}

#[tokio::test]
async fn only_selected_managed_files_survive_interruption_readback_and_return() {
    let pair = Pair::new();
    let host = pair.local();
    let text = host.save_attachment(ID, "note.txt", b"selected").unwrap();
    let pdf = host
        .save_attachment(ID, "paper.pdf", b"%PDF-1.7\nsynthetic\n%%EOF\n")
        .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let photo = host
        .save_attachment(ID, "image.png", png.get_ref())
        .unwrap();
    let bad = host
        .save_attachment(ID, "invalid.txt", b"secret\0payload")
        .unwrap();
    let malformed = host.save_attachment(ID, "invalid.pdf", b"secret").unwrap();
    let outside = host
        .save_attachment("asst-2", "other.txt", b"other assistant")
        .unwrap();
    let unselected = host
        .save_attachment(ID, "PRIVATE_FILE.txt", b"untouched")
        .unwrap();
    let mut body=format!("Files\n\nAttached file: {text}\nAttached image: {photo}\nAttached file: {pdf}\nAttached file: {bad}\nAttached file: {malformed}\nAttached file: {outside}\nAttached file: {unselected}");
    #[cfg(unix)]
    {
        let link = host.attachment_dir(ID).unwrap().join("linked.txt");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        body.push_str(&format!("\nAttached file: {}", link.display()));
    }
    chat(&host, ID, "files", &body);
    let preview = pair.inspect(Role::Source);
    assert!(preview.selected_files.is_empty());
    assert_eq!(
        preview
            .assets
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        vec!["note.txt", "image.png", "paper.pdf", "PRIVATE_FILE.txt"]
    );
    let offer = |files| Request::Offer {
        files,
        approval: preview.approval.clone(),
        ready: pair.inspect(Role::Destination).ready.unwrap(),
        confirm_copy: true,
    };
    let mut forged = preview.assets[0].clone();
    forged.name = "other.txt".into();
    assert!(host.personal_transfer(offer(vec![forged])).is_err());
    assert!(host
        .personal_transfer(offer(vec![preview.assets[0].clone(); 2]))
        .is_err());
    let offered = host
        .personal_transfer(offer(preview.assets[..3].to_vec()))
        .unwrap();
    assert!(!offered.proof.unwrap().body.contains("PRIVATE_FILE"));
    let stage = pair.stage();
    let target = stage.target_id.clone().unwrap();
    assert_eq!(stage.verified_files, 3);
    let remote = pair.remote();
    assert!(!remote.data_dir().join("attachments").join(&target).exists());
    std::fs::write(&text, b"modified").unwrap();
    assert!(host
        .personal_transfer(Request::Freeze {
            approval: offered.approval,
            staged: stage.proof.unwrap(),
            confirm_read_only: true
        })
        .is_err());
    assert!(host.personal_get(ID).unwrap().archived_at.is_none());
    std::fs::write(&text, b"selected").unwrap();
    let frozen = pair.freeze();
    let conflict = remote
        .attachment_dir(&target)
        .unwrap()
        .join(format!("alfred-{}.png", preview.assets[1].sha256));
    std::fs::write(&conflict, b"wrong").unwrap();
    assert!(remote
        .personal_transfer(Request::Activate {
            approval: stage.approval,
            frozen: frozen.proof.unwrap(),
            confirm_provider: true,
            confirm_new_access: true
        })
        .is_err());
    assert!(remote.personal_get(&target).is_err());
    assert!(host.personal_send(ID, "stale", "late").is_err());
    std::fs::remove_file(conflict).unwrap();
    let activated = pair.activate();
    assert_eq!(activated.verified_files, 3);
    assert!(activated.assets.is_empty());
    let active = remote.personal_get(&target).unwrap();
    let incoming = &active
        .messages
        .iter()
        .find(|m| m.role == "human")
        .unwrap()
        .text;
    for (line, bytes) in incoming.lines().skip(2).take(3).zip([
        b"selected".as_slice(),
        png.get_ref().as_slice(),
        b"%PDF-1.7\nsynthetic\n%%EOF\n".as_slice(),
    ]) {
        let path = line.split_once(": ").unwrap().1;
        assert!(std::path::Path::new(path).starts_with(remote.attachment_dir(&target).unwrap()));
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    let returning = remote.save_attachment(&target, "new.txt", b"new").unwrap();
    chat(
        &remote,
        &target,
        "on-new",
        &format!("New\n\nAttached file: {returning}"),
    );
    let prepared = pair.inspect(Role::Destination);
    assert_eq!(prepared.assets.len(), 1);
    let preview = pair.receive_preview(&prepared.assets);
    let dest = host
        .attachment_dir(ID)
        .unwrap()
        .join(format!("alfred-{}.txt", prepared.assets[0].sha256));
    std::fs::write(&dest, b"keep this").unwrap();
    let failure = host.personal_transfer(Request::CheckReturn {
        approval: pair.inspect(Role::Source).approval,
        preview: preview.clone(),
    });
    assert!(failure.is_err());
    assert_eq!(std::fs::read(&dest).unwrap(), b"keep this");
    assert_eq!(
        pair.inspect(Role::Destination).approval.phase,
        Phase::Active
    );
    std::fs::remove_file(&dest).unwrap();
    let accepted_return = Some(pair.check_return(preview));
    assert!(!dest.exists());
    assert!(std::fs::read_dir(dest.parent().unwrap())
        .unwrap()
        .all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".alfred-")));
    let released = pair.run(
        Role::Destination,
        Request::Release {
            approval: prepared.approval,
            files: prepared.assets,
            accepted_return,
            confirm_read_only: true,
        },
    );
    assert_eq!(released.selected_files.len(), 1);
    let restored = pair.restore();
    assert_eq!(restored.verified_files, 4);
    let a = host.personal_get(ID).unwrap();
    assert_eq!(
        a.messages.iter().find(|m| m.role == "human").unwrap().text,
        body
    );
    let path = a
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "human")
        .unwrap()
        .text
        .split_once("Attached file: ")
        .unwrap()
        .1;
    assert_eq!(std::fs::read(path).unwrap(), b"new");
    assert_eq!(receipts(&a).unwrap().files.len(), 4);
}

fn relay(pair: &Pair, from: Role, to: Role) {
    let sender = pair.inspect(from);
    let manifest = sender.proof.unwrap();
    assert!(manifest.count > 1);
    for index in 0..manifest.count {
        let receiver = pair.inspect(to);
        assert_eq!(receiver.received, index);
        if index > 0 {
            assert_eq!(receiver.received_batch.as_ref(), Some(&manifest.body));
        }
        let premature = if to == Role::Source {
            Request::Restore {
                approval: receiver.approval.clone(),
                released: manifest.clone(),
                confirm_restore: true,
            }
        } else {
            Request::Stage {
                approval: receiver.approval.clone(),
                offer: manifest.clone(),
            }
        };
        assert!(pair.boot(to, true).personal_transfer(premature).is_err());
        let page = pair
            .run(
                from,
                Request::ReadPiece {
                    approval: sender.approval.clone(),
                    index,
                },
            )
            .proof
            .unwrap();
        assert_eq!(page.body, manifest.body);
        let upload = |proof| Request::AcceptPiece {
            approval: receiver.approval.clone(),
            proof,
            index,
        };
        let mut wrong = page.clone();
        wrong.part = Some("ZmFrZQ==".into());
        assert!(pair
            .boot(to, true)
            .personal_transfer(upload(wrong))
            .is_err());
        assert_eq!(pair.run(to, upload(page.clone())).received, index + 1);
        assert!(pair.boot(to, true).personal_transfer(upload(page)).is_err());
    }
}

#[tokio::test]
async fn resume_verified_chunks_both_ways_and_never_unpause_a_paused_owner() {
    let mut pair = Pair::new();
    pair.max_packet = 8192;
    let source = pair.local();
    chat(&source, ID, "long", &"a".repeat(4000));
    source
        .change_assistant(ID, |a| {
            a.paused = true;
            Ok(())
        })
        .unwrap();
    pair.offer();
    relay(&pair, Role::Source, Role::Destination);
    assert_eq!(pair.stage().received, 0);
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let remote = pair.remote();
    assert!(remote.personal_get(&target).unwrap().paused);
    remote
        .change_assistant(&target, |a| {
            a.paused = false;
            Ok(())
        })
        .unwrap();
    chat(&remote, &target, "more", &"b".repeat(4000));
    let released = pair.release().proof.unwrap();
    assert!(released.count > 1);
    let frozen = pair.inspect(Role::Source);
    assert_eq!(frozen.received, released.count);
    assert_eq!(frozen.received_batch, Some(released.body));
    assert_eq!(pair.restore().received, 0);
    let returned = source.personal_get(ID).unwrap();
    assert!(returned.paused);
    assert_eq!(returned.events.len(), 2);
}

#[tokio::test]
async fn return_preview_cannot_restore_or_stop_a_writer_and_a_changed_copy_needs_a_fresh_check() {
    let pair = Pair::new();
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let remote = pair.remote();
    let file = remote
        .save_attachment(&target, "new.txt", b"only by consent")
        .unwrap();
    chat(
        &remote,
        &target,
        "new",
        &format!("New\n\nAttached file: {file}"),
    );
    let approval = pair.inspect(Role::Source).approval;
    let release = |accepted_return| Request::Release {
        approval: pair.inspect(Role::Destination).approval,
        files: vec![],
        confirm_read_only: true,
        accepted_return,
    };
    assert!(remote.personal_transfer(release(None)).is_err());
    let old = pair.receive_preview(&[]);
    assert!(pair
        .local()
        .personal_transfer(Request::Restore {
            released: old.clone(),
            approval: approval.clone(),
            confirm_restore: true,
        })
        .is_err());
    assert!(remote
        .personal_transfer(release(Some(old.signature.clone())))
        .is_err());
    let accepted = pair.check_return(old.clone());
    assert!(pair
        .local()
        .personal_transfer(Request::ClearPieces {
            approval: approval.clone()
        })
        .is_err());
    assert_eq!(pair.inspect(Role::Source).approval.phase, Phase::Frozen);
    let items = pair.inspect(Role::Destination).assets;
    assert_eq!(items.len(), 1);
    let newer = pair.receive_preview(&items);
    assert_ne!(newer.body, old.body);
    assert!(pair
        .local()
        .personal_transfer(Request::CheckReturn {
            approval: approval.clone(),
            preview: old
        })
        .is_err());
    assert!(remote.personal_transfer(release(Some(accepted))).is_err());
    let ack = pair.check_return(newer.clone());
    chat(&remote, &target, "changed", "A new request while moving");
    assert!(remote
        .personal_transfer(Request::Release {
            approval: pair.inspect(Role::Destination).approval,
            files: items.clone(),
            confirm_read_only: true,
            accepted_return: Some(ack)
        })
        .is_err());
    assert_eq!(
        pair.inspect(Role::Destination).approval.phase,
        Phase::Active
    );
    assert!(remote.personal_get(&target).unwrap().archived_at.is_none());
    let final_proof = pair.release_files(items).proof.unwrap();
    assert_ne!(final_proof.body, newer.body);
    assert!(pair
        .local()
        .personal_transfer(Request::Restore {
            approval,
            released: newer,
            confirm_restore: true,
        })
        .is_err());
    pair.restore();
    let local = pair.local().personal_get(ID).unwrap();
    assert!(local
        .messages
        .iter()
        .any(|m| m.text == "A new request while moving"));
    assert!(local.archived_at.is_none());
}

#[tokio::test]
async fn invalid_staging_data_can_be_released_without_activating_or_resigning_it() {
    let pair = Pair::new();
    pair.offer();
    pair.stage();
    pair.freeze();
    let remote = pair.remote();
    let mut doc = remote.store().personal().unwrap().unwrap();
    let mut records = read::<Checkpoint>(&doc).unwrap();
    records.last_mut().unwrap().staged = None;
    doc.extra
        .insert(KEY.into(), serde_json::to_value(records).unwrap());
    remote.store().save_personal(&doc).unwrap();
    let blocked = pair.inspect(Role::Destination);
    assert!(blocked.blocker.is_some());
    assert!(blocked.proof.is_none());
    assert!(remote.personal_get(&blocked.target_id.unwrap()).is_err());
    pair.release();
    pair.restore();
    assert!(pair.local().personal_send(ID, "recovered", "hello").is_ok());
}

#[tokio::test]
async fn receiving_machine_checks_the_whole_document_before_taking_return_pieces() {
    let pair = Pair::new();
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let remote = pair.remote();
    let path = remote
        .save_attachment(&target, "large.txt", &vec![b'a'; 512 * 1024])
        .unwrap();
    chat(
        &remote,
        &target,
        "size",
        &format!("Large\n\nAttached file: {path}"),
    );
    let before = pair.inspect(Role::Destination);
    pair.run(
        Role::Destination,
        Request::PrepareReturn {
            approval: before.approval.clone(),
            files: before.assets.clone(),
            index: None,
        },
    );
    let preview = pair.run(
        Role::Destination,
        Request::PrepareReturn {
            approval: before.approval.clone(),
            files: before.assets.clone(),
            index: Some(0),
        },
    );
    assert_eq!(preview.approval.phase, Phase::Active);
    let local = pair.local();
    let mut doc = local.store().personal().unwrap().unwrap();
    let mut trial = doc.clone();
    trial
        .extra
        .insert("other".into(), json!("\"".repeat(4 * 1024 * 1024)));
    assert!(pieces::document_size(&trial).is_err());
    doc.extra.insert(
        "unrelated".into(),
        json!("x".repeat(apex_provenance::MAX_BYTES - 768 * 1024)),
    );
    local.store().save_personal(&doc).unwrap();
    let approval = pair.inspect(Role::Source).approval;
    let result = local.personal_transfer(Request::AcceptPiece {
        approval,
        proof: preview.proof.unwrap(),
        index: 0,
    });
    assert!(result
        .err()
        .is_some_and(|reason| reason.contains("enough room")));
    assert_eq!(pair.inspect(Role::Source).received, 0);
    assert!(remote.personal_get(&target).unwrap().archived_at.is_none());
}

#[tokio::test]
async fn verified_restore_can_reclaim_its_inbox_after_other_data_uses_the_margin() {
    let pair = Pair::new();
    pair.offer();
    pair.stage();
    pair.freeze();
    pair.activate();
    let preview = pair.receive_preview(&[]);
    let accepted = pair.check_return(preview.clone());
    let local = pair.local();
    let mut doc = local.store().personal().unwrap().unwrap();
    doc.extra.insert(
        "unrelated".into(),
        json!("x".repeat(apex_provenance::MAX_BYTES - 160 * 1024)),
    );
    let prior = pieces::framed_document_size(&doc).unwrap();
    assert!(prior < apex_provenance::MAX_BYTES);
    assert!(pieces::check_commit(&doc, Some(prior - 1)).is_err());
    local.store().save_personal(&doc).unwrap();
    doc.extra
        .insert("tooLarge".into(), json!("x".repeat(160 * 1024)));
    assert!(pieces::check_commit(&doc, Some(usize::MAX)).is_err());
    drop(doc);
    assert!(!pair.check_return(preview).is_empty());
    pair.run(
        Role::Destination,
        Request::Release {
            approval: pair.inspect(Role::Destination).approval,
            files: vec![],
            confirm_read_only: true,
            accepted_return: Some(accepted),
        },
    );
    assert_eq!(pair.restore().approval.phase, Phase::Restored);
    let restored = local.store().personal().unwrap().unwrap();
    assert!(!restored.extra.contains_key(pieces::INBOX));
    assert!(pieces::framed_document_size(&restored).unwrap() < prior);
    assert!(pieces::document_size(&restored).is_err());
    assert_eq!(
        restored.extra["unrelated"].as_str().unwrap().len(),
        apex_provenance::MAX_BYTES - 160 * 1024
    );
}

#[tokio::test]
async fn return_of_a_large_attachment_fits_the_desktop_receipts_before_release() {
    let pair = Pair::new();
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let remote = pair.remote();
    let contents = "reviewed payload\n".repeat(65_000);
    let path = remote
        .save_attachment(&target, "reviewed.txt", contents.as_bytes())
        .unwrap();
    chat(
        &remote,
        &target,
        "big",
        &format!("Large\n\nAttached file: {path}"),
    );
    let assets = pair.inspect(Role::Destination).assets;
    assert_eq!(assets.len(), 1);
    let preview = pair.receive_preview(&assets);
    assert!(preview.count > 1);
    let accepted_return = Some(pair.check_return(preview.clone()));
    assert_eq!(
        pair.inspect(Role::Destination).approval.phase,
        Phase::Active
    );
    let released = pair
        .run(
            Role::Destination,
            Request::Release {
                approval: pair.inspect(Role::Destination).approval,
                files: assets,
                confirm_read_only: true,
                accepted_return,
            },
        )
        .proof
        .unwrap();
    assert_eq!(preview.body, released.body);
    assert_ne!(preview.signature, released.signature);
    assert_eq!(pair.restore().verified_files, 1);
}

#[tokio::test]
async fn replacement_needs_local_folder_and_exact_review_then_new_decision_and_future_occurrence() {
    let pair = Pair::new();
    let source = pair.local();
    source.change_assistant(ID,|a|{
        let hash=personal::OperationSpec{tool:crate::personal_worker::COMMAND_TOOL.into(), host:a.host_id.clone(),cwd:a.allowed_folders[0].clone(),argv:vec!["PRIVATE_ORIGINAL".into()],plan:None}.hash();
        a.schedules.push(serde_json::from_value(json!({"id":"s-1","goal":"Task","argv":["PRIVATE_ORIGINAL"],"everyMs":600000,"nextAt":1,"status":"active","createdAt":1,"paramsHash":hash,"runs":3,"decision":{"id":"pd-1","kind":"schedule","status":"approved","paramsHash":hash,"prompt":"PRIVATE_APPROVAL","openedAt":1,"decidedAt":2}})).unwrap());
        a.counters.schedule=1;
        a.counters.decision=1;
        Ok(())
    }).unwrap();
    let offered = pair.offer();
    assert_eq!(offered.jobs.len(), 1);
    assert!(!offered.proof.unwrap().body.contains("PRIVATE_"));
    pair.stage();
    pair.freeze();
    let active = pair.activate();
    let target = active.target_id.unwrap();
    let remote = pair.remote();
    let folder = remote.data_dir().join("reviewed");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.to_string_lossy().into_owned();
    let original = active.jobs[0].clone();
    let review = |schedule, confirm_replacement| Request::ReviewSchedule {
        approval: pair.inspect(Role::Destination).approval,
        schedule,
        folder: folder.clone(),
        argv: vec!["echo".into(), "PRIVATE_REPLACEMENT".into()],
        confirm_replacement,
    };
    assert!(remote
        .personal_transfer(review(original.clone(), true))
        .is_err());
    remote
        .change_assistant(&target, |a| {
            a.allowed_folders.push(folder.clone());
            Ok(())
        })
        .unwrap();
    let mut altered = original.clone();
    altered.every_ms = Some(900000);
    assert!(remote.personal_transfer(review(altered, true)).is_err());
    assert!(remote
        .personal_transfer(review(original.clone(), false))
        .is_err());
    let proposed = remote
        .personal_transfer(review(original.clone(), true))
        .unwrap();
    assert!(proposed.blocker.is_some());
    assert_eq!(proposed.bindings.len(), 1);
    assert_eq!(proposed.bindings[0].source_version, original.version);
    assert!(remote
        .personal_transfer(review(original.clone(), true))
        .is_err());
    let a = remote.personal_get(&target).unwrap();
    let schedule = &a.schedules[0];
    assert_eq!(schedule.status, ScheduleStatus::Proposed);
    assert!(schedule.next_at.is_none());
    let decision = schedule.decision.as_ref().unwrap();
    remote
        .personal_decide(
            &target,
            "new-review",
            &decision.id,
            &decision.params_hash,
            true,
        )
        .unwrap();
    let at = personal::now();
    let tools = crate::personal_worker::WorkerTools {
        reason: Arc::new(|_, _, _| panic!()),
        execute: Arc::new(|_, _| panic!()),
        tool: Arc::new(|_| Some(false)),
    };
    assert!(remote.personal_step(&tools).await.unwrap());
    let a = remote.personal_get(&target).unwrap();
    assert_eq!(a.schedules[0].status, ScheduleStatus::Active);
    assert!(a.schedules[0].next_at.is_some_and(|t| t > at));
    assert_eq!(a.schedules[0].runs, 0);
    assert!(!remote.personal_step(&tools).await.unwrap());
    assert!(remote.personal_transfer(review(original, true)).is_err());
    assert!(!pair
        .release()
        .proof
        .unwrap()
        .body
        .contains("PRIVATE_REPLACEMENT"));
    let restored = pair.restore();
    assert_eq!(restored.bindings.len(), 1);
    let a = source.personal_get(ID).unwrap();
    assert_eq!(a.schedules.len(), 1);
    assert!(a.schedules[0].paused && a.schedules[0].next_at.is_none());
}

#[tokio::test]
async fn an_ignored_setting_offer_never_blocks_a_move() {
    use crate::alfred::{
        home::Card,
        policy::Attention,
        proposals::{Change, Proposal},
    };
    let pair = Pair::new();
    let host = pair.local();
    let blocker = || pair.inspect(Role::Source).blocker;
    assert_eq!(blocker(), None);
    chat(&host, ID, "offer", "keep me posted");
    host.change_assistant(ID, |a| {
        let change = Change::Attention {
            attention: Attention::Posted,
        };
        a.messages.last_mut().unwrap().card = Some(Card::Proposal {
            proposal: Proposal {
                change,
                words: "keep me posted".into(),
                accepted: None,
            },
        });
        Ok(())
    })
    .unwrap();
    assert!(
        blocker().unwrap().contains("Finish pending"),
        "it was only just asked"
    );
    chat(&host, ID, "next", "What is running?");
    assert_eq!(blocker(), None);
}

fn device(id: &str) -> DevicePeer {
    DevicePeer {
        id: id.to_owned(),
        revision: 1,
    }
}

struct TrialPair {
    name: String,
    local: Arc<TestSigner>,
    peer: Arc<TestSigner>,
}

impl Pairing for TrialPair {
    fn recovery_uid(&self) -> Option<u32> {
        Some(1000)
    }

    fn commit_creation(&self, _: &DevicePeer, save: &mut dyn FnMut() -> Result<()>) -> Result<()> {
        save()
    }

    fn endpoint(&self, peer: Option<&DevicePeer>) -> Result<String> {
        if peer.is_some_and(|p| p.revision != 1) {
            return Err("Pairing changed".into());
        }
        Ok(format!("{}-key", self.name))
    }

    fn identity(&self, _: &Route, _: Role) -> Result<Arc<dyn Identity>> {
        Ok(Arc::new(Link {
            local: self.local.clone(),
            peer: self.peer.clone(),
        }))
    }
}

fn record_spend(host: &Host, id: &str, micros: u64) {
    host.change_assistant(id, |a| {
        a.budget.daily_limit_micros = Some(200);
        a.add_cost(personal::CostEntry {
            at: personal::now(),
            purpose: "reply".into(),
            kind: "text".into(),
            source: personal::CostSource::Reported,
            micros: Some(micros),
            input_tokens: None,
            output_tokens: None,
            bytes_out: 0,
            endpoint: "PRIVATE_ENDPOINT".into(),
        });
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn paired_desktop_roundtrip_then_empty_vps_preserves_agent_and_daily_spending() {
    let mut pair = Pair::new();
    pair.paired = true;
    let host = pair.local();
    chat(&host, ID, "before", "first");
    host.personal_memory_add(ID, "the first fact").unwrap();
    record_spend(&host, ID, 120);
    let offered = pair.offer();
    assert!(!offered.proof.unwrap().body.contains("PRIVATE_ENDPOINT"));
    let resume = pair
        .local()
        .transfer_command(Request::Locations, None, None)
        .unwrap();
    assert_eq!(resume["pending"][0]["route"], json!(pair.route));
    assert_eq!(resume["pending"][0]["canCancel"], true);
    let mut different = pair.route.clone();
    different.destination_host_id = "another".into();
    assert!(pair
        .local()
        .transfer_command(Request::InspectRoute { route: different }, None, None)
        .is_err());
    pair.stage();
    pair.freeze();
    let frozen = pair
        .local()
        .transfer_command(Request::Locations, None, None)
        .unwrap();
    assert_eq!(frozen["pending"][0]["route"], resume["pending"][0]["route"]);
    assert_eq!(
        frozen["pending"][0]["targetId"],
        resume["pending"][0]["targetId"]
    );
    assert_eq!(frozen["pending"][0]["canCancel"], false);
    let id = pair.activate().target_id.unwrap();
    let remote = pair.remote();
    let moved = remote.personal_get(&id).unwrap();
    assert_eq!(moved.spent_today(personal::now()), 120);
    assert_eq!(moved.budget.daily_limit_micros, Some(200));
    assert_eq!(moved.facts[0].text, "the first fact");
    let mut nested = pair.route.clone();
    nested.source_host_id = pair.route.destination_host_id.clone();
    nested.source_assistant_id = id.clone();
    nested.destination_host_id = "other".into();
    nested.source_endpoint_id = pair.route.destination_endpoint_id.clone();
    nested.destination_endpoint_id = "other-key".into();
    assert!(remote
        .transfer_command(Request::InspectRoute { route: nested }, None, None)
        .is_ok());
    chat(&remote, &id, "while-away", "second");
    record_spend(&remote, &id, 80);
    remote
        .personal_memory_add(&id, "remember the return")
        .unwrap();
    // Removing the provider offered for the original move must prevent a
    // fresh import without stranding the live agent or its signed return.
    remote
        .change_assistant(ID, |a| {
            a.privacy.local_only = true;
            Ok(())
        })
        .unwrap();
    let release = pair.release();
    assert!(release.ready.is_none());
    assert!(release.proof.unwrap().count > 0);
    pair.restore();
    let restored = pair.local().personal_get(ID).unwrap();
    assert_eq!(restored.spent_today(personal::now()), 200);
    assert_eq!(restored.costs[0].endpoint, "PRIVATE_ENDPOINT");
    assert_eq!(restored.facts.last().unwrap().text, "remember the return");
    assert_eq!(restored.messages.last().unwrap().text, "Reply to second");
    assert_eq!(
        pair.local()
            .transfer_command(Request::Locations, None, None)
            .unwrap()["pending"],
        json!([])
    );

    pair.route.destination_host_id = "vps".into();
    pair.route.destination_endpoint_id = "vps-key".into();
    pair.destination = Default::default();
    let empty = pair.remote();
    assert!(empty.store().personal().unwrap().is_none());
    let profile = restored.profile.unwrap();
    empty
        .store()
        .save_session(&json!({"profiles":[profile]}))
        .unwrap();
    let choices = empty
        .transfer_command(
            Request::Locations,
            Some("vps".into()),
            Some(device("paired-client")),
        )
        .unwrap();
    assert!(!choices.to_string().contains("PRIVATE_PERSONA"));
    assert_eq!(choices["providers"][0]["name"], "Synthetic provider");
    pair.route.profile_assistant_id = choices["providers"][0]["id"].as_str().unwrap().into();
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let migrated = empty.personal_get(&target).unwrap();
    assert_eq!(migrated.facts, restored.facts);
    assert_eq!(migrated.messages, restored.messages);
    assert_eq!(migrated.spent_today(personal::now()), 200);
    assert_eq!(empty.store().personal().unwrap().unwrap().version, 1);
    pair.release();
    pair.restore();
    // A repeat visit to the very same pair gets a new identity. An offline
    // message addressed to the previous visit must not reach the next one.
    pair.offer();
    pair.stage();
    pair.freeze();
    let again = pair.activate().target_id.unwrap();
    assert_ne!(again, target);
    assert!(empty.personal_send(&target, "old", "stale").is_err());
    assert_eq!(
        empty.personal_get(&again).unwrap().messages,
        restored.messages
    );
    pair.release();
    pair.restore();
    assert_eq!(
        pair.local()
            .personal_get(ID)
            .unwrap()
            .spent_today(personal::now()),
        200
    );
}

#[tokio::test]
async fn a_paired_request_cannot_claim_another_client_or_export_the_hosts_own_agent() {
    let mut pair = Pair::new();
    pair.paired = true;
    let inspect = || Request::InspectRoute {
        route: pair.route.clone(),
    };
    let client = || Some(device(&pair.route.client_endpoint_id));
    let dest = || Some(pair.route.destination_host_id.clone());
    assert!(pair
        .remote()
        .transfer_command(inspect(), dest(), client())
        .is_ok());
    assert!(pair
        .remote()
        .transfer_command(inspect(), None, None)
        .is_err());
    assert!(pair
        .remote()
        .transfer_command(inspect(), dest(), Some(device("other")))
        .is_err());
    assert!(pair
        .remote()
        .transfer_command(inspect(), None, client())
        .is_err());
    assert!(pair
        .remote()
        .transfer_command(inspect(), Some("wrong".into()), client())
        .is_err());
    assert!(pair
        .local()
        .transfer_command(inspect(), Some("laptop".into()), client())
        .is_err());
    assert!(pair
        .local()
        .transfer_command(Request::Inspect, None, None)
        .is_err());
    pair.offer();
    pair.stage();
    pair.freeze();
    pair.remote()
        .change_assistant(ID, |a| {
            a.privacy.local_only = true;
            Ok(())
        })
        .unwrap();
    let blocked = pair.inspect(Role::Destination);
    assert!(blocked.blocker.is_some());
    pair.release();
    pair.restore();
    assert!(pair.local().personal_get(ID).unwrap().archived_at.is_none());
}

fn settle_worker(host: &Host, id: &str, micros: u64) {
    use crate::assistant_tasks::*;
    let a = host.personal_get(id).unwrap();
    let project = crate::personal_workspace::ProjectRef {
        host_id: a.host_id.clone(),
        workspace_id: "sandbox".into(),
        cwd: host.data_dir().to_string_lossy().into_owned(),
    };
    let owner = TaskOwner {
        host_id: a.host_id.clone(),
        workspace_id: project.workspace_id.clone(),
        cwd: project.cwd.clone(),
        conversation_id: "test".into(),
    };
    let input = HandoffPreparation {
        request_id: format!("job-{id}"),
        batch_id: "batch".into(),
        revision: 1,
        owner: owner.clone(),
        original_request: "private worker request".into(),
        brief: "private brief".into(),
        mode: TaskMode::ReadOnly,
        review_criteria: vec![],
        context: None,
        destination: TaskDestination {
            thread_id: Some("job".into()),
            workers: vec!["reader".into()],
            new_thread: false,
            new_thread_title: None,
        },
        lineage: Some(AssistantLineage {
            assistant: crate::personal_workspace::AssistantRef {
                host_id: a.host_id.clone(),
                assistant_id: id.into(),
            },
            project,
            source_event_id: "pe-1".into(),
            delegation_id: "delegation".into(),
        }),
    };
    let authority = StandingHandoffAuthority {
        budget_day: a.local_day_start(personal::now()),
        remaining_budget_micros: Some(200),
        worker_hash: "test".into(),
        policy_hash: "test".into(),
        unknown_cost_accepted: false,
        always_ask: vec![],
    };
    let ledger = &host.assistant_tasks;
    let task = ledger
        .prepare_handoff_authorized(input, Some(authority))
        .unwrap();
    let (_, run) = ledger
        .begin_attempt(&task.id, task.revision, &owner)
        .unwrap();
    ledger
        .finish_attempt(
            &task.id,
            &run,
            TaskOutcome {
                status: TaskStatus::Cancelled,
                result: None,
                result_data: task.result_data,
                usage: Some(TaskUsage {
                    input_tokens: None,
                    output_tokens: None,
                    cost_micros: Some(micros),
                    unknown_cost_turns: 0,
                }),
            },
        )
        .unwrap();
}

#[tokio::test]
async fn worker_spending_follows_the_budget_day_and_is_counted_once_per_visit() {
    let mut pair = Pair::new();
    pair.paired = true;
    record_spend(&pair.local(), ID, 20);
    settle_worker(&pair.local(), ID, 40);
    let today = personal::now();
    let spent = |host: &Host, id: &str, at| {
        host.effective_personal_spent_today(&host.personal_get(id).unwrap(), at)
    };
    assert_eq!(spent(&pair.local(), ID, today), 60);
    for before in [60, 130] {
        let offered = pair.offer();
        assert!(!offered
            .proof
            .unwrap()
            .body
            .contains("private worker request"));
        pair.stage();
        pair.freeze();
        assert_eq!(spent(&pair.local(), ID, today), before);
        let target = pair.activate().target_id.unwrap();
        assert_eq!(spent(&pair.remote(), &target, today), before);
        settle_worker(&pair.remote(), &target, 70);
        assert_eq!(spent(&pair.remote(), &target, today), before + 70);
        pair.release();
        pair.restore();
        assert_eq!(spent(&pair.local(), ID, today), before + 70);
        assert_eq!(spent(&pair.local(), ID, today + 2 * 86_400_000), 0);
    }
}

#[tokio::test]
async fn avatar_reservations_beyond_the_rolling_charge_limit_survive_a_return() {
    let mut pair = Pair::new();
    pair.paired = true;
    record_spend(&pair.local(), ID, 1);
    pair.local()
        .change_assistant(ID, |a| {
            a.costs.resize(personal::MAX_COSTS, a.costs[0].clone());
            Ok(())
        })
        .unwrap();
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    pair.remote()
        .change_assistant(&target, |a| {
            let mut cost = a.costs[0].clone();
            cost.purpose = "avatar".into();
            cost.micros = Some(10);
            a.costs.push(cost);
            Ok(())
        })
        .unwrap();
    pair.release();
    pair.restore();
    let restored = pair.local().personal_get(ID).unwrap();
    assert_eq!(restored.costs.len(), personal::MAX_COSTS + 1);
    assert_eq!(
        restored.spent_today(personal::now()),
        personal::MAX_COSTS as u64 + 10
    );
    assert_eq!(restored.costs[0].endpoint, "PRIVATE_ENDPOINT");
}

#[tokio::test]
async fn only_the_current_local_offer_can_be_cancelled_without_the_other_machine() {
    let mut pair = Pair::new();
    pair.paired = true;
    let first = pair.offer().target_id.unwrap();
    pair.stage();
    let cancel = |id: &str| Request::CancelOffer {
        route: pair.route.clone(),
        target_id: id.to_string(),
    };
    assert!(pair
        .remote()
        .transfer_command(
            cancel(&first),
            Some("server".into()),
            Some(device("paired-client"))
        )
        .is_err());
    assert!(pair
        .local()
        .transfer_command(cancel("wrong"), None, None)
        .is_err());
    let staged = pair.inspect(Role::Destination).proof.unwrap();
    let approval = pair.inspect(Role::Source).approval;
    pair.local()
        .transfer_command(cancel(&first), None, None)
        .unwrap();
    assert!(pair
        .local()
        .transfer_command(
            Request::Freeze {
                approval,
                staged,
                confirm_read_only: true
            },
            None,
            None
        )
        .is_err());
    let mut another = pair.route.clone();
    another.destination_host_id = "other".into();
    assert!(pair
        .local()
        .transfer_command(Request::InspectRoute { route: another }, None, None)
        .is_ok());
    // Reconnecting can retire the abandoned stage. No new write is possible
    // with its receipts and the old cancellation cannot affect a new visit.
    pair.release();
    let second = pair.offer().target_id.unwrap();
    assert!(pair
        .local()
        .transfer_command(cancel(&first), None, None)
        .is_err());
    pair.stage();
    pair.freeze();
    assert!(pair
        .local()
        .transfer_command(cancel(&second), None, None)
        .is_err());
    assert_eq!(pair.inspect(Role::Source).approval.phase, Phase::Frozen);
    pair.activate();
}

#[tokio::test]
async fn delayed_return_receipt_only_proves_the_completed_visit_after_moving_onward() {
    let mut pair = Pair::new();
    pair.paired = true;
    chat(&pair.local(), ID, "before", "portable");
    pair.offer();
    pair.stage();
    pair.freeze();
    let old = pair.activate().target_id.unwrap();
    let released = pair.release();
    let receipt = |route: Route, target_id: String| Request::ReturnReceipt { route, target_id };
    let request = || receipt(pair.route.clone(), old.clone());
    assert!(pair
        .local()
        .transfer_command(request(), None, None)
        .is_err());
    let committed = pair.restore().proof.unwrap();

    let mut onward = Pair {
        home: pair.home.clone(),
        source: pair.source.clone(),
        destination: Default::default(),
        route: Route {
            destination_host_id: "vps".into(),
            destination_endpoint_id: "vps-key".into(),
            ..pair.route.clone()
        },
        max_packet: pair.max_packet,
        paired: true,
    };
    let profile = pair.local().personal_get(ID).unwrap().profile.unwrap();
    onward.route.profile_assistant_id = format!("profile:{}", digest(&profile.id).unwrap());
    onward
        .remote()
        .store()
        .save_session(&json!({"profiles":[profile]}))
        .unwrap();
    onward.offer();
    onward.stage();
    onward.freeze();
    let current = onward.activate().target_id.unwrap();

    let local = pair.local();
    assert!(local
        .transfer_command(
            Request::InspectRoute {
                route: pair.route.clone()
            },
            None,
            None
        )
        .unwrap_err()
        .contains("Resume the existing move"));
    assert!(local
        .transfer_command(receipt(pair.route.clone(), current.clone()), None, None)
        .is_err());
    assert!(local
        .transfer_command(receipt(onward.route.clone(), old.clone()), None, None)
        .is_err());
    assert!(local
        .transfer_command(request(), Some("laptop".into()), Some(device("other")))
        .is_err());
    assert!(pair
        .remote()
        .transfer_command(
            request(),
            Some("server".into()),
            Some(device("paired-client"))
        )
        .is_err());
    *pair.source.deny_on.lock().unwrap() = 1;
    assert!(local.transfer_command(request(), None, None).is_err());
    let proof = local.transfer_command(request(), None, None).unwrap();
    let restored: Proof = serde_json::from_value(proof).unwrap();
    assert_eq!(restored.body, committed.body);
    pair.run(
        Role::Destination,
        Request::AcknowledgeReturn {
            approval: released.approval,
            restored,
        },
    );
    assert!(pair
        .remote()
        .personal_get(&old)
        .unwrap()
        .messages
        .is_empty());
    assert!(local.personal_send(ID, "late", "locked").is_err());
    chat(&onward.remote(), &current, "after", "still active");
}

#[tokio::test]
async fn delayed_return_cleanup_preserves_a_newer_visit_on_the_same_route() {
    let mut pair = Pair::new();
    pair.paired = true;
    chat(&pair.local(), ID, "first", "original chat");
    pair.offer();
    pair.stage();
    pair.freeze();
    let old = pair.activate().target_id.unwrap();
    let released = pair.release();
    pair.restore();

    pair.offer();
    pair.stage();
    pair.freeze();
    let newer = pair.activate();
    let proof = pair
        .local()
        .transfer_command(
            Request::ReturnReceipt {
                route: pair.route.clone(),
                target_id: old.clone(),
            },
            None,
            None,
        )
        .unwrap();
    let restored: Proof = serde_json::from_value(proof).unwrap();
    let ack = |approval| {
        pair.remote().transfer_command(
            Request::AcknowledgeReturn {
                approval,
                restored: restored.clone(),
            },
            Some("server".into()),
            Some(device("paired-client")),
        )
    };
    let mut wrong = released.approval.clone();
    wrong.revision += 1;
    assert!(ack(wrong).is_err());
    let mut wrong = released.approval.clone();
    wrong.digest.clear();
    assert!(ack(wrong).is_err());
    assert!(!pair
        .remote()
        .personal_get(&old)
        .unwrap()
        .messages
        .is_empty());
    ack(released.approval.clone()).unwrap();
    assert!(ack(released.approval).is_err());
    assert!(pair
        .remote()
        .personal_get(&old)
        .unwrap()
        .messages
        .is_empty());
    assert!(pair.inspect(Role::Destination).approval == newer.approval);
    chat(
        &pair.remote(),
        &newer.target_id.unwrap(),
        "new",
        "still active",
    );
    pair.release();
    pair.restore();
    assert!(pair
        .local()
        .personal_get(ID)
        .unwrap()
        .messages
        .iter()
        .any(|m| m.text == "still active"));
}

#[tokio::test]
async fn only_a_signed_durable_return_compacts_duplicate_history_and_keeps_old_ids_locked() {
    let mut pair = Pair::new();
    pair.paired = true;
    chat(&pair.local(), ID, "first", &"a".repeat(10000));
    pair.local().personal_memory_add(ID, "portable").unwrap();
    let mut previous = None;
    for visit in 0..2 {
        pair.offer();
        pair.stage();
        pair.freeze();
        let target = pair.activate().target_id.unwrap();
        let remote = pair.remote();
        let attachment = (visit == 1).then(|| {
            let path = remote
                .save_attachment(&target, "keep.txt", b"local")
                .unwrap();
            chat(&remote, &target, "new", &format!("Attached file: {path}"));
            path
        });
        let locations = |client| {
            pair.remote()
                .transfer_command(
                    Request::Locations,
                    Some("server".into()),
                    Some(device(client)),
                )
                .unwrap()
        };
        let released = pair.release();
        let restored = pair.restore().proof.unwrap();
        assert_eq!(
            locations("paired-client")["returnReceipts"],
            json!([{"route":pair.route,"targetId":target,
                "revision":released.approval.revision,"digest":released.approval.digest}])
        );
        assert!(locations("another-client").get("returnReceipts").is_none());
        let persisted = pair.inspect(Role::Source).proof.unwrap();
        assert_eq!(restored.body, persisted.body);
        let ack = |restored| Request::AcknowledgeReturn {
            approval: released.approval.clone(),
            restored,
        };
        let mut forged = restored.clone();
        forged.body.push(' ');
        for wrong in previous.take().into_iter().chain([forged]) {
            assert!(remote
                .transfer_command(
                    ack(wrong),
                    Some("server".into()),
                    Some(device("paired-client"))
                )
                .is_err());
        }
        assert!(!remote.personal_get(&target).unwrap().messages.is_empty());
        assert!(pair.inspect(Role::Destination).proof.is_some());
        let compacted = pair.run(Role::Destination, ack(persisted));
        assert!(locations("paired-client").get("returnReceipts").is_none());
        assert!(compacted.proof.is_none());
        assert!(compacted.ready.is_some());
        assert!(pair.inspect(Role::Destination).proof.is_none());
        let old = pair.remote().personal_get(&target).unwrap();
        if let Some(path) = attachment {
            assert_eq!(std::fs::read(path).unwrap(), b"local");
            assert!(!old.messages.is_empty());
        } else {
            assert!(old.messages.is_empty() && old.events.is_empty() && old.facts.is_empty());
        }
        assert!(remote.personal_send(&target, "stale", "late").is_err());
        let writer = pair.local().personal_get(ID).unwrap();
        assert!(writer.messages.iter().any(|m| m.text.len() >= 10000));
        assert_eq!(writer.facts[0].text, "portable");
        previous = Some(restored);
    }
}

#[tokio::test]
async fn losing_the_grant_at_activation_never_publishes_attachments() {
    let mut pair = Pair::new();
    pair.paired = true;
    let host = pair.local();
    let path = host.save_attachment(ID, "note.txt", b"fixture").unwrap();
    chat(&host, ID, "files", &format!("Attached file: {path}"));
    let preview = pair.inspect(Role::Source);
    assert_eq!(preview.assets.len(), 1);
    pair.run(
        Role::Source,
        Request::Offer {
            files: preview.assets,
            approval: preview.approval,
            ready: pair.inspect(Role::Destination).ready.unwrap(),
            confirm_copy: true,
        },
    );
    let stage = pair.stage();
    let frozen = pair.freeze();
    let target = stage.target_id.unwrap();
    let remote = pair.remote();
    // Permit the initial check, then simulate a revoke at final publication.
    *pair.destination.deny_on.lock().unwrap() = 2;
    let error = remote
        .transfer_command(
            Request::Activate {
                approval: stage.approval,
                frozen: frozen.proof.unwrap(),
                confirm_provider: true,
                confirm_new_access: true,
            },
            Some("server".into()),
            Some(device("paired-client")),
        )
        .unwrap_err();
    assert_eq!(error, "Pairing changed at commit");
    assert!(!pair
        .destination
        .issued
        .lock()
        .unwrap()
        .iter()
        .any(|packet| packet.starts_with(&signed("activated:"))));
    assert!(!remote.data_dir().join("attachments").join(&target).exists());
    assert!(remote.personal_get(&target).is_err());
    assert_eq!(
        pair.inspect(Role::Destination).approval.phase,
        Phase::Staged
    );
    assert_eq!(pair.activate().verified_files, 1);
}

#[tokio::test]
async fn unknown_cli_cost_keeps_its_spending_hold_across_a_move_and_return() {
    let mut pair = Pair::new();
    pair.paired = true;
    for host in [pair.local(), pair.remote()] {
        host.change_assistant(ID, |a| {
            a.profile.as_mut().unwrap().backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            Ok(())
        })
        .unwrap();
    }
    let host = pair.local();
    chat(&host, ID, "test", "message");
    record_spend(&host, ID, 0);
    host.change_assistant(ID, |a| {
        a.budget.unknown_cost_ok = false;
        let entry = a.costs.last_mut().unwrap();
        entry.endpoint = crate::personal_worker::endpoint(a.profile.as_ref().unwrap());
        entry.source = personal::CostSource::Unknown;
        entry.micros = None;
        Ok(())
    })
    .unwrap();
    let held = |a: &PersonalAssistant| {
        crate::personal_worker::spend_hold(a, a.profile.as_ref().unwrap(), &a.events[0], 0)
            .is_some()
    };
    assert!(held(&host.personal_get(ID).unwrap()));
    let offered = pair.offer();
    assert!(!offered.proof.unwrap().body.contains("api.openai.com"));
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    let mut imported = pair.remote().personal_get(&target).unwrap();
    assert!(held(&imported));
    imported.budget.unknown_cost_ok = true;
    assert!(!held(&imported));
    pair.release();
    pair.restore();
    assert!(held(&host.personal_get(ID).unwrap()));
}

#[tokio::test]
async fn active_pc_forwards_to_vps_without_the_first_host_and_only_the_last_writer_can_return() {
    for controller in [
        None,
        Some(Controller::Paired),
        Some(Controller::Destination),
    ] {
        let mut first = Pair::new();
        first.paired = true;
        chat(&first.local(), ID, "first", "from laptop");
        record_spend(&first.local(), ID, 40);
        first.offer();
        first.stage();
        let original = first.freeze().approval;
        let active = first.activate();
        let receipt = |approval| {
            first.remote().transfer_command(
                Request::ActivationReceipt { approval },
                Some("server".into()),
                Some(device("paired-client")),
            )
        };
        let middle = active.target_id.clone().unwrap();
        let pc = first.remote();
        chat(&pc, &middle, "second", "from PC");
        record_spend(&pc, &middle, 50);
        let earlier = first.inspect(Role::Destination).approval;
        let accepted = first.check_return(first.receive_preview(&[]));
        first.destination.serial.store(10, Ordering::SeqCst);
        let second = Pair {
            home: first.home.clone(),
            source: first.destination.clone(),
            destination: Default::default(),
            route: Route {
                source_host_id: "server".into(),
                source_endpoint_id: "destination-key".into(),
                source_assistant_id: middle.clone(),
                destination_host_id: "third".into(),
                destination_endpoint_id: "third-key".into(),
                profile_assistant_id: ID.into(),
                client_endpoint_id: if controller.is_none() {
                    "pc-client"
                } else {
                    "paired-client"
                }
                .into(),
                controller,
            },
            paired: true,
            max_packet: first.max_packet,
        };
        let third = second.remote();
        let input = json!({"name":"Other","folder":third.data_dir().join("work"),"profile":pc.personal_get(ID).unwrap().profile});
        third
            .personal_create(serde_json::from_value(input).unwrap())
            .unwrap();
        // No contact with the first host while moving PC -> third machine.
        let mut wrong = second.route.clone();
        wrong.client_endpoint_id = "another-client".into();
        wrong.controller = Some(Controller::Paired);
        assert!(pc
            .transfer_command(
                Request::InspectRoute { route: wrong },
                Some("server".into()),
                Some(device("another-client"))
            )
            .is_err());
        second.offer();
        let return_early = || {
            pc.transfer_command(
                Request::Release {
                    approval: earlier.clone(),
                    accepted_return: Some(accepted.clone()),
                    files: vec![],
                    confirm_read_only: true,
                },
                Some("server".into()),
                Some(device("paired-client")),
            )
        };
        assert!(return_early().is_err());
        second.stage();
        second.freeze();
        let locked = second.inspect(Role::Source);
        assert_eq!(locked.approval.phase, Phase::Frozen);
        assert!(return_early().is_err());
        assert!(pc.personal_send(&middle, "late", "not delivered").is_err());
        let activated = second.activate();
        second.run(
            Role::Source,
            Request::AcknowledgeActivation {
                approval: locked.approval,
                active: activated.proof.unwrap(),
            },
        );
        // The laptop reconnects after the PC has already forwarded and
        // folded its own copy. Only the original activation can be proved.
        let reissued = receipt(original.clone()).unwrap();
        assert_eq!(reissued["body"], active.proof.unwrap().body);
        first.run(
            Role::Source,
            Request::AcknowledgeActivation {
                approval: original.clone(),
                active: serde_json::from_value(reissued).unwrap(),
            },
        );
        assert!(first.inspect(Role::Source).proof.is_none());
        assert!(return_early().is_err());
        let target = activated.target_id.unwrap();
        let moved = third.personal_get(&target).unwrap();
        assert_eq!(moved.spent_today(personal::now()), 90);
        assert_eq!(moved.messages.last().unwrap().text, "Reply to from PC");
        assert!(return_early().is_err());
        assert!(first
            .local()
            .personal_send(ID, "late", "not delivered")
            .is_err());
        let path = third
            .save_attachment(&target, "new.txt", b"third host")
            .unwrap();
        chat(&third, &target, "third", &format!("Attached file: {path}"));
        third
            .personal_memory_add(&target, "remember third")
            .unwrap();
        record_spend(&third, &target, 60);
        let assets = second.inspect(Role::Destination).assets;
        assert_eq!(assets.len(), 1);
        second.release_files(assets);
        assert!(return_early().is_err());
        second.restore();
        assert!(return_early().is_err());
        let assets = first.inspect(Role::Destination).assets;
        assert_eq!(assets.len(), 1);
        first.release_files(assets);
        assert!(receipt(original).is_err());
        first.restore();
        let returned = first.local().personal_get(ID).unwrap();
        assert_eq!(returned.facts.last().unwrap().text, "remember third");
        assert!(returned.messages.iter().any(|m| m.text == "from laptop"));
        assert!(returned
            .messages
            .iter()
            .any(|m| m.text == "Reply to from PC"));
        assert!(returned.events.iter().any(|e| matches!(&e.source, personal::EventSource::Human { text, .. } if text == "from laptop")));
        assert_eq!(returned.spent_today(personal::now()), 150);
        let file = returned
            .messages
            .iter()
            .find_map(|m| m.text.strip_prefix("Attached file: "))
            .unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"third host");
        assert!(third
            .personal_send(&target, "late", "not delivered")
            .is_err());
        assert!(pc.personal_send(&middle, "late", "not delivered").is_err());
    }
}

#[tokio::test]
async fn only_creator_can_export_a_remote_agent_and_large_offers_fit_local_receipts() {
    let mut pair = Pair::new();
    pair.paired = true;
    pair.route.controller = Some(Controller::Destination);
    let remote = pair.local();
    let local = pair.remote();
    let inspect = |client: &str| {
        let mut route = pair.route.clone();
        route.client_endpoint_id = client.into();
        remote.transfer_command(
            Request::InspectRoute { route },
            Some("laptop".into()),
            Some(device(client)),
        )
    };
    assert!(inspect("paired-client").is_err());
    let profile = remote.personal_get(ID).unwrap().profile;
    let input = json!({"name":"Created remotely","folder":remote.data_dir().join("remote-work"),"profile":profile});
    let created = remote
        .personal_create_for(
            serde_json::from_value(input).unwrap(),
            Some(device("paired-client")),
        )
        .unwrap();
    assert!(personal::PersonalAssistantView::from(&created)
        .extra
        .get("ownerTransferCreator")
        .is_none());
    pair.route.source_assistant_id = created.id;
    let mut wrong = pair.route.clone();
    wrong.client_endpoint_id = "other".into();
    assert!(remote
        .transfer_command(
            Request::InspectRoute { route: wrong },
            Some("laptop".into()),
            Some(device("other"))
        )
        .is_err());
    let locations = remote
        .transfer_command(
            Request::Locations,
            Some("laptop".into()),
            Some(device("paired-client")),
        )
        .unwrap();
    assert_eq!(
        locations["movable"],
        json!([pair.route.source_assistant_id])
    );
    let id = &pair.route.source_assistant_id;
    let path = remote
        .save_attachment(id, "large.txt", &vec![b'x'; 1100000])
        .unwrap();
    chat(&remote, id, "sample", &format!("Attached file: {path}"));
    let from = pair.inspect(Role::Source);
    let to = pair.inspect(Role::Destination);
    let offer = pair.run(
        Role::Source,
        Request::Offer {
            approval: from.approval,
            ready: to.ready.unwrap(),
            confirm_copy: true,
            files: from.assets,
        },
    );
    let manifest = offer.proof.unwrap();
    assert!(manifest.count > 1);
    for index in 0..manifest.count {
        let proof = pair
            .run(
                Role::Source,
                Request::ReadPiece {
                    approval: offer.approval.clone(),
                    index,
                },
            )
            .proof
            .unwrap();
        let request = Request::AcceptPiece {
            approval: to.approval.clone(),
            proof,
            index,
        };
        let envelope = json!({"cmd":"personal_transfer","args":{"request":request}}).to_string();
        assert!(serde_json::to_string(&envelope).unwrap().len() < 1024 * 1024 - 64 * 1024);
        pair.run(Role::Destination, request);
    }
    pair.stage();
    pair.freeze();
    let active = pair.activate();
    assert_eq!(active.verified_files, 1);
    assert!(local
        .personal_get(&active.target_id.unwrap())
        .unwrap()
        .archived_at
        .is_none());
}

#[tokio::test]
async fn three_host_loops_fold_only_after_exact_activation_and_keep_old_ids_locked() {
    let mut pair = Pair::new();
    pair.paired = true;
    let hosts = ["laptop", "server", "vps"];
    let keys = [
        pair.source.clone(),
        pair.destination.clone(),
        Arc::new(TestSigner::default()),
    ];
    for (i, signer) in keys.iter().enumerate() {
        signer.serial.store(100 * (i + 1), Ordering::SeqCst);
    }
    let body = "a".repeat(12000);
    chat(&pair.local(), ID, "large", &body);
    pair.local().personal_memory_add(ID, "remember me").unwrap();
    let profile = pair.local().personal_get(ID).unwrap().profile;
    let mut previous = None;
    for i in 0..9 {
        let from = i % 3;
        let to = (i + 1) % 3;
        pair.source = keys[from].clone();
        pair.destination = keys[to].clone();
        pair.route.source_host_id = hosts[from].into();
        pair.route.destination_host_id = hosts[to].into();
        pair.route.source_endpoint_id = format!("{}-key", hosts[from]);
        pair.route.destination_endpoint_id = format!("{}-key", hosts[to]);
        let remote = pair.remote();
        // On the third hop the original assistant is frozen. Select a
        // configured provider from the actual destination picker each time.
        if i < 3 {
            remote
                .store()
                .save_session(&json!({"profiles":[profile]}))
                .unwrap();
        }
        let choices = remote
            .transfer_command(
                Request::Locations,
                Some(hosts[to].into()),
                Some(device("paired-client")),
            )
            .unwrap();
        pair.route.profile_assistant_id = choices["providers"][0]["id"].as_str().unwrap().into();
        pair.offer();
        pair.stage();
        let frozen = pair.freeze();
        let receipt = |approval| {
            pair.remote().transfer_command(
                Request::ActivationReceipt { approval },
                Some(hosts[to].into()),
                Some(device("paired-client")),
            )
        };
        assert!(receipt(frozen.approval.clone()).is_err());
        let active = pair.activate();
        let mut wrong = frozen.approval.clone();
        wrong.attempt.push('0');
        assert!(receipt(wrong).is_err());
        let mut wrong = frozen.approval.clone();
        wrong.revision += 1;
        assert!(receipt(wrong).is_err());
        let mut wrong = frozen.approval.clone();
        wrong.digest.clear();
        assert!(receipt(wrong).is_err());
        *pair.destination.deny_on.lock().unwrap() = 1;
        assert!(receipt(frozen.approval.clone()).is_err());
        let proof: Proof =
            serde_json::from_value(receipt(frozen.approval.clone()).unwrap()).unwrap();
        assert_eq!(proof.body, active.proof.unwrap().body);
        let ack = |active| Request::AcknowledgeActivation {
            approval: frozen.approval.clone(),
            active,
        };
        let local = pair.local();
        let id = &pair.route.source_assistant_id;
        let mut forged = proof.clone();
        forged.body.push(' ');
        for wrong in previous.take().into_iter().chain([forged]) {
            assert!(local.transfer_command(ack(wrong), None, None).is_err());
        }
        assert!(!local.personal_get(id).unwrap().messages.is_empty());
        pair.run(Role::Source, ack(proof.clone()));
        assert!(local
            .transfer_command(ack(proof.clone()), None, None)
            .is_err());
        assert!(pair.inspect(Role::Source).proof.is_none());
        assert!(local.personal_send(id, "late", "stale").is_err());
        let saved = local.store().personal().unwrap().unwrap();
        assert!(!serde_json::to_string(&saved).unwrap().contains(&body));
        let target = active.target_id.unwrap();
        let writer = remote.personal_get(&target).unwrap();
        assert!(writer.messages.iter().any(|m| m.text == body));
        assert_eq!(writer.facts[0].text, "remember me");
        previous = Some(proof);
        pair.route.source_assistant_id = target;
    }
}

#[tokio::test]
async fn operator_recovery_requires_exact_unclaimed_agent_and_current_pairing() {
    let mut pair = Pair::new();
    pair.paired = true;
    pair.route.controller = Some(Controller::Destination);
    pair.route.source_endpoint_id = "laptop-key".into();
    let host = pair.local();
    let locations = |client| {
        host.transfer_command(
            Request::Locations,
            Some("laptop".into()),
            Some(device(client)),
        )
        .unwrap()
    };
    let original = locations("paired-client");
    assert_eq!(original["movable"], json!([]));
    let template = original["recovery"][0].clone();
    let grant = |v| serde_json::from_value(v).map_err(|_| INVALID.to_owned());
    let other = locations("other")["recovery"][0].clone();
    for (key, value) in [
        ("uid", json!(1001)),
        ("hostId", json!("elsewhere")),
        ("endpointId", json!("wrong")),
        ("createdAt", json!(42)),
        ("assistantId", json!("unknown")),
        ("pairingRevision", json!(2)),
        ("unexpected", json!(true)),
    ] {
        let mut wrong = template.clone();
        wrong[key] = value;
        assert!(host.recover_agent_owner(|| grant(wrong.clone())).is_err());
    }
    let first = std::cell::Cell::new(true);
    assert!(host
        .recover_agent_owner(|| grant(if first.replace(false) {
            template.clone()
        } else {
            other.clone()
        }))
        .is_err());
    assert_eq!(locations("paired-client")["movable"], json!([]));
    host.recover_agent_owner(|| grant(template.clone()))
        .unwrap();
    assert_eq!(locations("paired-client")["movable"], json!([ID]));
    assert_eq!(locations("other")["recovery"], json!([]));
    assert!(host.recover_agent_owner(|| grant(other.clone())).is_err());
    assert_eq!(locations("other")["movable"], json!([]));
    pair.offer();
    pair.stage();
    pair.freeze();
    let target = pair.activate().target_id.unwrap();
    assert!(pair
        .remote()
        .personal_get(&target)
        .unwrap()
        .archived_at
        .is_none());
}

#[tokio::test]
async fn compacted_return_preserves_local_links_and_rotated_request_identity() {
    let mut pair = Pair::new();
    pair.paired = true;
    let local = pair.local();
    chat(&local, ID, "pruned", "older");
    chat(&local, ID, "kept", "newer");
    let path = local.save_attachment(ID, "keep.txt", b"private").unwrap();
    let line = format!("Attached file: {path}");
    chat(&local, ID, "local", &line);
    local.personal_memory_add(ID, "memory").unwrap();
    pair.offer();
    pair.stage();
    let approval = pair.freeze().approval;
    let active = pair.activate();
    let target = active.target_id.unwrap();
    pair.run(
        Role::Source,
        Request::AcknowledgeActivation {
            approval,
            active: active.proof.unwrap(),
        },
    );
    let locked = local.personal_get(ID).unwrap();
    assert!(locked.messages.iter().any(|m| m.text == line));
    assert!(locked.facts[0].text.is_empty());
    pair.remote()
        .change_assistant(&target, |a| {
            let event = a.events.remove(0);
            a.messages
                .retain(|m| m.event_id.as_ref() != Some(&event.id));
            Ok(())
        })
        .unwrap();
    pair.release();
    pair.restore();
    let returned = local.personal_get(ID).unwrap();
    assert!(returned.events.iter().any(|e| e.request_id == "pruned"));
    assert!(returned
        .events
        .iter()
        .any(|e| matches!(&e.source, personal::EventSource::Human {text, ..} if text == "newer")));
    assert!(returned.messages.iter().any(|m| m.text == line));
    assert_eq!(returned.facts[0].text, "memory");
    assert_eq!(std::fs::read(path).unwrap(), b"private");
}
