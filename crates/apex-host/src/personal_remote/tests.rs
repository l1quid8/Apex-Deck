use super::*;
use crate::assistant_tasks::{
    AssistantLineage, HandoffPreparation, TaskDestination, TaskMode, TaskOwner, TaskStatus,
};
use crate::personal::{EventState, PersonalAssistant};
use crate::personal_handoff::{
    HandoffControlAction, HandoffControlInput, HandoffResolution, HandoffSelectInput,
    HandoffSelection, HandoffSlot, PendingHandoff,
};
use crate::personal_settings::{AllowedRemoteProject, RemoteProjectTools};
use crate::personal_workspace::{AssistantRef, ProjectRef};
use crate::{Host, HostPaths};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct TestHost {
    root: PathBuf,
    host: Arc<Host>,
}

impl Drop for TestHost {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TestHost {
    fn new(host_id: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "apex-remote-{host_id}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("host-id"), host_id).unwrap();
        let host = Host::new(
            HostPaths {
                data,
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        Self { root, host }
    }

    fn create_assistant(&self, name: &str, access: &str) -> PersonalAssistant {
        let folder = self.root.join(format!("alfred-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        self.host
            .personal_create(
                serde_json::from_value(json!({
                    "name": name,
                    "style": "Direct",
                    "folder": folder,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": name,
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": access,
                    }
                }))
                .unwrap(),
            )
            .unwrap()
    }

    fn save_workspace(&self, workspace_id: &str, name: &str, folder_name: &str) -> ProjectRef {
        let dir = self.root.join(folder_name);
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.canonicalize().unwrap().to_string_lossy().into_owned();
        let host_id = self.host.local_host_id().unwrap();
        let mut session = self
            .host
            .session_load()
            .unwrap()
            .unwrap_or_else(|| json!({ "version": 1, "workspaces": [], "profiles": [] }));
        session["workspaces"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": workspace_id, "hostId": host_id, "name": name, "path": cwd }));
        self.host.session_save(session).unwrap();
        ProjectRef {
            host_id,
            workspace_id: workspace_id.into(),
            cwd,
        }
    }
}

fn remote_agent(id: &str, name: &str, isolated_capable: bool) -> RemoteAgentInfo {
    RemoteAgentInfo {
        id: id.into(),
        name: name.into(),
        isolated_capable,
    }
}

fn attach_remote_project(
    host: &Host,
    assistant_id: &str,
    machine_host_id: &str,
    machine_name: &str,
    folder: &str,
    link_id: &str,
    carrier_id: &str,
    os: &str,
    projects: Vec<RemoteProjectInfo>,
) {
    host.personal_machine_link_with(
        assistant_id,
        machine_host_id,
        machine_name,
        folder,
        Some(link_id),
        Some(carrier_id),
        Some(os),
    )
    .unwrap();
    host.change_assistant(assistant_id, |a| {
        let link = a
            .machines
            .iter_mut()
            .find(|m| m.host_id == machine_host_id)
            .unwrap();
        link.projects = projects;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn test_5_not_allowed_rejections_and_carrier_device_separation() {
    let vps = TestHost::new("vps");
    let pc = TestHost::new("pc");
    let alfred = vps.create_assistant("Alfred", "full");
    let pc_project = pc.save_workspace("ws-deck", "apex-deck", "apex-deck");
    let alfred_ep = "a".repeat(64);

    // 1. Legacy MachineAllow (no link_id, no projects) gives no right to start threads
    //    and cannot accept project ticks until linked for threads.
    let legacy_folder = pc.root.join("legacy-cmd");
    let legacy = pc
        .host
        .personal_machine_allow(&alfred.id, "vps", &legacy_folder.to_string_lossy())
        .unwrap();
    assert!(legacy.link_id.is_empty());
    assert!(legacy.projects.is_empty());
    assert!(pc
        .host
        .personal_remote_projects_set(
            &alfred.id,
            "vps",
            vec![AllowedRemoteProject {
                workspace_id: pc_project.workspace_id.clone(),
                cwd: pc_project.cwd.clone(),
                tools: RemoteProjectTools::Ask,
                name: Some("apex-deck".into()),
            }],
        )
        .is_err());

    // 2. Link PC properly with a per-link key; tick only ws-deck.
    let key_info = pc.host.personal_link_key(&alfred.id, "vps").unwrap();
    assert_eq!(key_info.public_id.len(), 64);
    assert!(is_valid_endpoint_id(&key_info.public_id));
    let allow = pc
        .host
        .personal_machine_allow_with_link(
            &alfred.id,
            "vps",
            &legacy_folder.to_string_lossy(),
            Some(&key_info.link_id),
            Some(&alfred_ep),
            vec!["127.0.0.1:9999".into()],
        )
        .unwrap();
    assert_eq!(allow.link_id, key_info.link_id);
    assert!(allow.projects.is_empty(), "new link starts with zero allowed projects");

    // Unknown/unsaved folder rejected by validate_project_identity when ticking.
    let unsaved_dir = pc.root.join("not-a-workspace");
    std::fs::create_dir_all(&unsaved_dir).unwrap();
    assert!(pc
        .host
        .personal_remote_projects_set(
            &alfred.id,
            "vps",
            vec![AllowedRemoteProject {
                workspace_id: "ws-fake".into(),
                cwd: unsaved_dir.canonicalize().unwrap().to_string_lossy().into_owned(),
                tools: RemoteProjectTools::Ask,
                name: None,
            }],
        )
        .is_err());

    // Tick the real saved project.
    let ticked = pc
        .host
        .personal_remote_projects_set(
            &alfred.id,
            "vps",
            vec![AllowedRemoteProject {
                workspace_id: pc_project.workspace_id.clone(),
                cwd: pc_project.cwd.clone(),
                tools: RemoteProjectTools::Ask,
                name: Some("apex-deck".into()),
            }],
        )
        .unwrap();
    assert_eq!(ticked.projects.len(), 1);

    let real_owner = AssistantRef {
        host_id: "vps".into(),
        assistant_id: alfred.id.clone(),
    };
    let fake_owner = AssistantRef {
        host_id: "other-vps".into(),
        assistant_id: alfred.id.clone(),
    };
    let unticked = ProjectRef {
        host_id: "pc".into(),
        workspace_id: "ws-secret".into(),
        cwd: pc.root.join("secret").to_string_lossy().into_owned(),
    };
    // Unknown Alfred, unticked project, old link id all refused.
    assert!(check_machine_allow_for_job(&ticked, &fake_owner, &key_info.link_id, &pc_project).is_err());
    assert!(check_machine_allow_for_job(&ticked, &real_owner, &key_info.link_id, &unticked).is_err());
    assert!(check_machine_allow_for_job(&ticked, &real_owner, "old-link-id", &pc_project).is_err());
    assert_eq!(
        check_machine_allow_for_job(&ticked, &real_owner, &key_info.link_id, &pc_project).unwrap(),
        RemoteProjectTools::Ask
    );

    // 3. carrier_id may NEVER match a paired or revoked device id in devices.json.
    let live_dev = "b".repeat(64);
    let revoked_dev = "c".repeat(64);
    std::fs::write(
        vps.root.join("data/devices.json"),
        serde_json::to_vec(&json!({
            "devices": [{ "endpointId": live_dev }],
            "revoked": [{ "endpointId": revoked_dev }],
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(vps
        .host
        .personal_machine_link_with(
            &alfred.id,
            "pc",
            "PC",
            r"C:\Users\Tyler\apex-deck",
            Some(&key_info.link_id),
            Some(&live_dev),
            Some("windows"),
        )
        .is_err());
    assert!(vps
        .host
        .personal_machine_link_with(
            &alfred.id,
            "pc",
            "PC",
            r"C:\Users\Tyler\apex-deck",
            Some(&key_info.link_id),
            Some(&revoked_dev),
            Some("windows"),
        )
        .is_err());

    // Valid carrier_id succeeds.
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "pc",
        "PC",
        &pc_project.cwd,
        &key_info.link_id,
        &key_info.public_id,
        "windows",
        vec![RemoteProjectInfo {
            workspace_id: pc_project.workspace_id.clone(),
            cwd: pc_project.cwd.clone(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Ask,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    // 4. In-place mode, unknown agent, unticked project, changed job under used id all refused.
    let sent = vps
        .host
        .personal_send(&alfred.id, "req-refuse-1", "Fix login in apex-deck with Opussy")
        .unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events
                .iter_mut()
                .find(|e| e.id == sent.event_id)
                .unwrap()
                .state = EventState::Done;
            Ok(())
        })
        .unwrap();

    // In-place mode refused.
    let in_place = vps.host.commit_resolved_personal_handoff(
        &alfred.id,
        &sent.event_id,
        "Fix login".into(),
        pc_project.clone(),
        TaskDestination {
            thread_id: None,
            workers: vec!["jigga".into()],
            new_thread: true,
            new_thread_title: Some("Login".into()),
        },
        TaskMode::InPlace,
        "Starting".into(),
    );
    assert!(in_place.is_err(), "in-place mode must be refused for remote jobs");

    // Unknown agent refused.
    let unknown_agent = vps.host.commit_resolved_personal_handoff(
        &alfred.id,
        &sent.event_id,
        "Fix login".into(),
        pc_project.clone(),
        TaskDestination {
            thread_id: None,
            workers: vec!["ghost-agent".into()],
            new_thread: true,
            new_thread_title: Some("Login".into()),
        },
        TaskMode::Isolated,
        "Starting".into(),
    );
    assert!(unknown_agent.is_err(), "unknown remote agent must be refused");

    // Unticked project refused.
    let unticked_err = vps.host.commit_resolved_personal_handoff(
        &alfred.id,
        &sent.event_id,
        "Fix login".into(),
        unticked,
        TaskDestination {
            thread_id: None,
            workers: vec!["jigga".into()],
            new_thread: true,
            new_thread_title: Some("Login".into()),
        },
        TaskMode::Isolated,
        "Starting".into(),
    );
    assert!(unticked_err.is_err(), "unticked project must be refused");

    // Valid remote job succeeds and creates NO AssistantTask on Alfred's host.
    let ok = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &sent.event_id,
            "Fix login".into(),
            pc_project.clone(),
            TaskDestination {
                thread_id: None,
                workers: vec!["jigga".into()],
                new_thread: true,
                new_thread_title: Some("Login".into()),
            },
            TaskMode::Isolated,
            "Starting **Login** in apex-deck on PC with Opussy · can edit files".into(),
        )
        .unwrap();
    let HandoffOutcome::RemoteJob { job_id, .. } = ok else {
        panic!("expected RemoteJob outcome");
    };
    assert!(vps.host.assistant_tasks.list(None).unwrap().is_empty());

    // Changed job under the same id is refused!
    let changed = vps.host.commit_resolved_personal_handoff(
        &alfred.id,
        &sent.event_id,
        "DIFFERENT BRIEF".into(),
        pc_project.clone(),
        TaskDestination {
            thread_id: None,
            workers: vec!["jigga".into()],
            new_thread: true,
            new_thread_title: Some("Login".into()),
        },
        TaskMode::Isolated,
        "Starting".into(),
    );
    assert!(changed.is_err(), "changed job under used id must be refused");

    // Content hash guard detects mutation directly too.
    let saved_job = vps.host.personal_get(&alfred.id).unwrap().remote_jobs[0].clone();
    let mut mutated = saved_job.clone();
    mutated.brief = "Tampered brief".into();
    assert!(saved_job.verify_same_content(&mutated).is_err());
    assert_eq!(saved_job.id, job_id);
}

#[tokio::test]
async fn test_6_machine_decides_ceiling_and_offline_disallow() {
    let vps = TestHost::new("vps");
    let pc = TestHost::new("pc");
    let alfred_full = vps.create_assistant("AlfredFull", "full");
    let alfred_ask = vps.create_assistant("AlfredAsk", "ask");
    let alfred_ro = vps.create_assistant("AlfredReadOnly", "read");

    // 1. Machine Ask blocks auto-start even when Alfred has Full access.
    let ceiling_full = AlfredCeiling::from_assistant(
        &alfred_full,
        TaskMode::Isolated,
        &["jigga".into()],
        true,
        None,
        None,
    );
    assert!(ceiling_full.auto_start);
    assert!(
        !ceiling_full.may_auto_start(RemoteProjectTools::Ask, false),
        "machine Ask must prevent auto-start even when Alfred is Full"
    );
    assert!(ceiling_full.may_auto_start(RemoteProjectTools::Full, false));
    assert!(
        !ceiling_full.may_auto_start(RemoteProjectTools::Full, true),
        "paused Alfred must prevent auto-start even when machine is Full"
    );

    // 2. Machine Full NEVER overrides Alfred's Ask or ReadOnly ceiling!
    let ceiling_ask = AlfredCeiling::from_assistant(
        &alfred_ask,
        TaskMode::Isolated,
        &["jigga".into()],
        false,
        None,
        None,
    );
    assert!(
        !ceiling_ask.may_auto_start(RemoteProjectTools::Full, false),
        "Full on machine must never override Alfred's Ask ceiling"
    );
    let ceiling_ro = AlfredCeiling::from_assistant(
        &alfred_ro,
        TaskMode::ReadOnly,
        &["jigga".into()],
        true,
        None,
        None,
    );
    assert!(ceiling_ro.read_only);
    assert!(ceiling_ro.check_mode(TaskMode::Isolated).is_err());
    assert!(ceiling_ro.check_mode(TaskMode::ReadOnly).is_ok());

    // 3. Offline disallow on PC cancels unstarted remote-owned tasks, detaches
    //    running tasks without cancelling them, and leaves a second assistant's key intact!
    let alfred_ep = "d".repeat(64);
    let other_ep = "e".repeat(64);
    let dir = pc.root.join("allow-folder");
    let k1 = pc.host.personal_link_key(&alfred_full.id, "vps").unwrap();
    let k2 = pc.host.personal_link_key("asst-other", "vps-2").unwrap();
    pc.host
        .personal_machine_allow_with_link(
            &alfred_full.id,
            "vps",
            &dir.to_string_lossy(),
            Some(&k1.link_id),
            Some(&alfred_ep),
            vec![],
        )
        .unwrap();
    pc.host
        .personal_machine_allow_with_link(
            "asst-other",
            "vps-2",
            &dir.to_string_lossy(),
            Some(&k2.link_id),
            Some(&other_ep),
            vec![],
        )
        .unwrap();
    assert!(pc.host.personal_link_secret(&k1.link_id).unwrap().is_some());
    assert!(pc.host.personal_link_secret(&k2.link_id).unwrap().is_some());

    // Seed an unstarted task and a running task owned by alfred_full@vps on PC.
    let proj = pc.save_workspace("ws-1", "repo", "repo");
    let owner = TaskOwner {
        workspace_id: proj.workspace_id.clone(),
        cwd: proj.cwd.clone(),
        host_id: "pc".into(),
        conversation_id: "conv-1".into(),
    };
    let make_prep = |req: &str| HandoffPreparation {
        request_id: req.into(),
        batch_id: req.into(),
        owner: owner.clone(),
        revision: 1,
        original_request: "Work".into(),
        brief: "Work".into(),
        destination: TaskDestination {
            thread_id: Some("t1".into()),
            workers: vec!["jigga".into()],
            new_thread: false,
            new_thread_title: None,
        },
        mode: TaskMode::ReadOnly,
        review_criteria: vec![],
        context: None,
        lineage: Some(AssistantLineage {
            assistant: AssistantRef {
                host_id: "vps".into(),
                assistant_id: alfred_full.id.clone(),
            },
            project: proj.clone(),
            source_event_id: "pe-1".into(),
            delegation_id: req.into(),
        }),
    };
    let unstarted = pc
        .host
        .assistant_tasks
        .prepare_handoff(make_prep("remote-unstarted"))
        .unwrap();
    let started = pc
        .host
        .assistant_tasks
        .prepare_handoff_authorized(
            make_prep("remote-started"),
            Some(crate::assistant_tasks::StandingHandoffAuthority {
                policy_hash: "p".into(),
                worker_hash: "w".into(),
                budget_day: 0,
                remaining_budget_micros: None,
                unknown_cost_accepted: true,
            }),
        )
        .unwrap();
    let (started, _run_id) = pc
        .host
        .assistant_tasks
        .begin_attempt(&started.id, started.revision, &owner)
        .unwrap();

    // Disallow works completely offline.
    let receipt = pc
        .host
        .personal_machine_disallow(&alfred_full.id, "vps")
        .unwrap();
    assert!(receipt.removed);
    assert_eq!(receipt.cancelled_tasks, vec![unstarted.id.clone()]);
    assert_eq!(receipt.detached_tasks, vec![started.id.clone()]);

    // Unstarted is Cancelled; running is still Running and marked remoteDetached=true.
    let after_unstarted = pc.host.assistant_tasks.get(&unstarted.id).unwrap().unwrap();
    assert_eq!(after_unstarted.status, TaskStatus::Cancelled);
    let after_started = pc.host.assistant_tasks.get(&started.id).unwrap().unwrap();
    assert_eq!(after_started.status, TaskStatus::Running);
    assert_eq!(
        after_started.result_data.as_ref().unwrap()["remoteDetached"],
        json!(true)
    );

    // Only alfred_full's permission & key were removed; asst-other stays intact!
    let remaining_allows = pc.host.personal_machine_allowed().unwrap().allows;
    assert_eq!(remaining_allows.len(), 1);
    assert_eq!(remaining_allows[0].assistant_id, "asst-other");
    assert!(pc.host.personal_link_secret(&k1.link_id).unwrap().is_none());
    assert!(pc.host.personal_link_secret(&k2.link_id).unwrap().is_some());
}

#[tokio::test]
async fn test_9_windows_paths_and_opaque_remote_names() {
    for valid in [
        "/Users/tyler/apex-deck",
        r"C:\Users\Tyler\Apex Deck",
        "D:/repos/apex-deck",
        r"\\?\C:\Users\Tyler\Apex Deck",
        r"\\?\UNC\fileserver\share\repo",
        r"\\fileserver\share\repo",
    ] {
        assert!(is_valid_remote_absolute_path(valid), "should accept: {valid}");
    }
    for invalid in [
        "",
        "relative/path",
        r"C:relative\path",
        r"\\?\not-a-drive",
        r"\\server-only",
        "C:\\bad\0path",
        "C:\\bad\npath",
    ] {
        assert!(!is_valid_remote_absolute_path(invalid), "should reject: {invalid}");
    }

    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let win_folder = r"\\?\C:\Users\Tyler\OpaqueDirNameThatDiffersFromLabel";
    let link_id = "win-link-1";
    let carrier = "1".repeat(64);
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "pc",
        "Windows PC",
        win_folder,
        link_id,
        &carrier,
        "windows",
        vec![RemoteProjectInfo {
            workspace_id: "ws-win".into(),
            cwd: win_folder.into(),
            name: "Apex Deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    let a = vps.host.personal_get(&alfred.id).unwrap();
    let win_project = ProjectRef {
        host_id: "pc".into(),
        workspace_id: "ws-win".into(),
        cwd: win_folder.into(),
    };
    // Alfred uses the machine-provided name, NEVER Path::file_name on the Windows path.
    assert_eq!(remote_project_label(&a, &win_project), "Apex Deck");
    assert_eq!(vps.host.delegation_project_for(&a, &win_project), "Apex Deck");

    // Resolve and commit a job for the Windows remote project.
    let sent = vps
        .host
        .personal_send(
            &alfred.id,
            "win-req-1",
            "Have Opussy fix the Windows build in Apex Deck on my PC in a new thread called WinFix",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let resolution = vps
        .host
        .resolve_personal_handoff(&a, &sent.event_id, None, false)
        .unwrap();
    let HandoffResolution::Start {
        project,
        destination,
        brief,
        mode,
        sentence,
    } = resolution
    else {
        panic!("expected immediate start for unambiguous Windows PC project");
    };
    assert_eq!(project, win_project);
    assert!(sentence.contains("Apex Deck on Windows PC"), "{sentence}");
    assert!(!sentence.contains("OpaqueDirName"), "{sentence}");

    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events
                .iter_mut()
                .find(|e| e.id == sent.event_id)
                .unwrap()
                .state = EventState::Done;
            Ok(())
        })
        .unwrap();
    let outcome = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &sent.event_id,
            brief,
            project,
            destination,
            mode,
            sentence,
        )
        .unwrap();
    assert!(matches!(outcome, HandoffOutcome::RemoteJob { .. }));
    assert!(vps.host.assistant_tasks.list(None).unwrap().is_empty());
    let saved = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(saved.remote_jobs.len(), 1);
    assert_eq!(saved.remote_jobs[0].project.cwd, win_folder);
    assert_eq!(saved.remote_jobs[0].state, RemoteJobState::Waiting);
}

#[tokio::test]
async fn test_10_late_job_expires_on_both_ends_for_waiting_and_sent() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let win_folder = r"C:\Users\Tyler\apex-deck";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "pc",
        "PC",
        win_folder,
        "link-exp",
        &"2".repeat(64),
        "windows",
        vec![RemoteProjectInfo {
            workspace_id: "ws-1".into(),
            cwd: win_folder.into(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    let created = 1_000_000u64;
    let project = ProjectRef {
        host_id: "pc".into(),
        workspace_id: "ws-1".into(),
        cwd: win_folder.into(),
    };
    let make_job = |id: &str| {
        RemoteJob::new(NewRemoteJob {
            id: id.into(),
            link_id: "link-exp".into(),
            host_id: "pc".into(),
            project: project.clone(),
            source_event_id: "pe-1".into(),
            delegation_id: id.into(),
            announcement_id: format!("ann-{id}"),
            original_request: "Fix build".into(),
            brief: "Fix build".into(),
            destination: TaskDestination {
                thread_id: None,
                workers: vec!["jigga".into()],
                new_thread: true,
                new_thread_title: Some("Build".into()),
            },
            mode: TaskMode::Isolated,
            review_criteria: vec![],
            ceiling: AlfredCeiling::default(),
            budget_day: None,
            spend_limit_micros: None,
            created_at: created,
        })
    };
    let waiting_job = make_job("job-waiting");
    let mut sent_job = make_job("job-sent");
    sent_job.mark_sent(created + 5_000).unwrap();
    assert_eq!(sent_job.state, RemoteJobState::Sent);

    vps.host
        .change_assistant(&alfred.id, |a| {
            a.remote_jobs.push(waiting_job);
            a.remote_jobs.push(sent_job);
            Ok(())
        })
        .unwrap();

    // Before 24h: neither expires.
    vps.host.personal_tick(created + REMOTE_JOB_TTL_MS - 1).unwrap();
    let before = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(before.remote_jobs[0].state, RemoteJobState::Waiting);
    assert_eq!(before.remote_jobs[1].state, RemoteJobState::Sent);

    // At 24h: BOTH Waiting AND Sent expire, and Alfred asks whether each is still wanted.
    vps.host.personal_tick(created + REMOTE_JOB_TTL_MS).unwrap();
    let after = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(after.remote_jobs[0].state, RemoteJobState::Expired);
    assert_eq!(after.remote_jobs[1].state, RemoteJobState::Expired);
    let questions: Vec<_> = after
        .messages
        .iter()
        .filter(|m| m.text.contains("wasn't accepted within 24 hours"))
        .collect();
    assert_eq!(questions.len(), 2, "both Waiting and Sent jobs post expiry question");

    // Receiving-end guard: after expires_at, creating for first time is refused,
    // while reporting an existing receipt is still allowed!
    let expired = &after.remote_jobs[1];
    assert!(check_remote_job_expiry(expired, false, created + REMOTE_JOB_TTL_MS).is_err());
    assert!(check_remote_job_expiry(expired, true, created + REMOTE_JOB_TTL_MS).is_ok());

    // Alfred-side status update after Expired refuses a late first-time acceptance,
    // but accepts a receipt proving pre-expiry acceptance.
    let mut late_accept = expired.clone();
    assert!(late_accept
        .apply_status_update(RemoteStatusUpdate {
            revision: 1,
            state: RemoteJobState::Accepted,
            machine_task_id: Some("t-1".into()),
            thread_id: None,
            run_id: None,
            machine_status: Some(TaskStatus::Queued),
            accepted_at: Some(created + REMOTE_JOB_TTL_MS + 10),
            refusal_reason: None,
            reported_cost_micros: None,
            unknown_cost_turns: None,
        })
        .is_err());

    let mut pre_expiry_receipt = expired.clone();
    assert!(pre_expiry_receipt
        .apply_status_update(RemoteStatusUpdate {
            revision: 1,
            state: RemoteJobState::Settled,
            machine_task_id: Some("t-1".into()),
            thread_id: Some("room-1".into()),
            run_id: Some("run-1".into()),
            machine_status: Some(TaskStatus::Done),
            accepted_at: Some(created + 10_000),
            refusal_reason: None,
            reported_cost_micros: None,
            unknown_cost_turns: None,
        })
        .unwrap());
    assert_eq!(pre_expiry_receipt.state, RemoteJobState::Settled);
}

#[tokio::test]
async fn correction_1_paired_device_cannot_grant_keep_alive_or_widen_thread_links() {
    let pc = TestHost::new("pc");
    let folder = pc.root.join("cmd-folder");
    let folder_str = folder.to_string_lossy().into_owned();
    let alfred_ep = "a".repeat(64);
    let check: Arc<dyn Fn() -> Result<(), String> + Send + Sync> = Arc::new(|| Ok(()));
    let caller = crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported);

    // 1. New commands are refused via call_from_device AND call_from_confined_device.
    for intent in [
        json!({"cmd": "personal_remote_projects_set", "args": {"assistantId": "asst-1", "assistantHostId": "vps", "projects": []}}),
        json!({"cmd": "personal_machine_disallow", "args": {"assistantId": "asst-1", "assistantHostId": "vps"}}),
        json!({"cmd": "personal_link_key", "args": {"assistantId": "asst-1", "assistantHostId": "vps"}}),
        json!({"cmd": "personal_machine_allow", "args": {"assistantId": "asst-1", "assistantHostId": "vps", "folder": folder_str, "linkId": "l1", "alfredEndpointId": alfred_ep}}),
        json!({"cmd": "personal_machine_allow", "args": {"assistantId": "asst-1", "assistantHostId": "vps", "folder": folder_str, "alfredAddrs": ["127.0.0.1:1"]}}),
    ] {
        assert!(
            pc.host
                .call_from_device(
                    intent.clone(),
                    "f".repeat(64),
                    "sess-1".into(),
                    1,
                    apex_core::GeneratedUiCapability::Unsupported,
                )
                .await
                .is_err(),
            "call_from_device must refuse {intent}"
        );
        assert!(
            pc.host
                .call_from_confined_device(intent.clone(), caller.clone(), Arc::clone(&check))
                .await
                .is_err(),
            "call_from_confined_device must refuse {intent}"
        );
    }

    // 2. Plain personal_machine_allow from a paired device works ONLY when no thread link exists.
    let single = pc
        .host
        .personal_machine_allow_from_device("asst-legacy", "vps", &folder_str, None, None, &[])
        .unwrap();
    assert!(!single.has_thread_link());

    // 3. Once a thread link exists locally, a paired device's personal_machine_allow
    //    is REFUSED (cannot add, keep alive, or widen projects or a link!).
    let key = pc.host.personal_link_key("asst-linked", "vps").unwrap();
    pc.host
        .personal_machine_allow_with_link(
            "asst-linked",
            "vps",
            &folder_str,
            Some(&key.link_id),
            Some(&alfred_ep),
            vec![],
        )
        .unwrap();
    assert!(
        pc.host
            .personal_machine_allow_from_device("asst-linked", "vps", &folder_str, None, None, &[])
            .is_err(),
        "paired device must not touch an assistant with an existing thread link"
    );

    // 4. Calling personal_link_key again while an active key exists does NOT overwrite the active key!
    let pending = pc.host.personal_link_key("asst-linked", "vps").unwrap();
    assert_ne!(pending.link_id, key.link_id);
    assert!(
        pc.host.personal_link_secret(&key.link_id).unwrap().is_some(),
        "active key must remain intact until protected personal_machine_allow activates a new link"
    );
    assert!(
        pc.host.personal_link_secret(&pending.link_id).unwrap().is_none(),
        "pending key must not be active yet"
    );
}

#[tokio::test]
async fn correction_2_ceiling_tighten_only_and_remote_budget_reservation() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let win_folder = r"C:\Users\Tyler\repo";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "pc",
        "PC",
        win_folder,
        "link-b",
        &"3".repeat(64),
        "windows",
        vec![RemoteProjectInfo {
            workspace_id: "ws-1".into(),
            cwd: win_folder.into(),
            name: "repo".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    // Disjoint allowed_endpoints tighten to Some([]), blocking EVERY endpoint (never widening to None!).
    let a = AlfredCeiling {
        auto_start: true,
        read_only: false,
        local_only: false,
        allowed_endpoints: Some(vec!["api.anthropic.com".into()]),
        max_workers: 2,
        allowed_workers: vec!["jigga".into(), "mythos".into()],
        daily_limit_micros: Some(500_000),
        spend_limit_micros: Some(500_000),
        budget_day: Some(100),
        unknown_cost_ok: true,
    };
    let b = AlfredCeiling {
        auto_start: false,
        read_only: true,
        local_only: true,
        allowed_endpoints: Some(vec!["api.openai.com".into()]),
        max_workers: 1,
        allowed_workers: vec!["jigga".into()],
        daily_limit_micros: Some(200_000),
        spend_limit_micros: Some(150_000),
        budget_day: Some(100),
        unknown_cost_ok: false,
    };
    let tight = a.tighten(&b);
    assert!(!tight.auto_start);
    assert!(tight.read_only);
    assert!(tight.local_only);
    assert_eq!(tight.allowed_endpoints, Some(vec![]));
    assert_eq!(tight.max_workers, 1);
    assert_eq!(tight.allowed_workers, vec!["jigga"]);
    assert_eq!(tight.daily_limit_micros, Some(200_000));
    assert_eq!(tight.spend_limit_micros, Some(150_000));
    assert!(!tight.unknown_cost_ok);

    // Verify Some([]) blocks even a scripted/local endpoint!
    let profile: apex_core::ParticipantConfig = serde_json::from_value(json!({
        "id": "jigga",
        "display_name": "Opussy",
        "backend": { "kind": "scripted", "lines": [] },
        "access": "full",
    }))
    .unwrap();
    assert!(tight.check_worker_profile(&profile).is_err());

    // Tightening with a LOOSER ceiling never loosens!
    let looser = b.tighten(&a);
    assert!(!looser.auto_start);
    assert!(looser.read_only);
    assert!(looser.local_only);
    assert_eq!(looser.spend_limit_micros, Some(150_000));

    // Daily budget reservation on Alfred's host blocks a second job when exhausted,
    // and frees the reservation once the first job is cancelled!
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.budget.daily_limit_micros = Some(100_000);
            Ok(())
        })
        .unwrap();
    let proj = ProjectRef {
        host_id: "pc".into(),
        workspace_id: "ws-1".into(),
        cwd: win_folder.into(),
    };
    let s1 = vps
        .host
        .personal_send(&alfred.id, "budget-1", "Fix tests in repo")
        .unwrap();
    let s2 = vps
        .host
        .personal_send(&alfred.id, "budget-2", "Fix docs in repo")
        .unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            for e in &mut a.events {
                e.state = EventState::Done;
            }
            Ok(())
        })
        .unwrap();
    let dest = TaskDestination {
        thread_id: None,
        workers: vec!["jigga".into()],
        new_thread: true,
        new_thread_title: Some("Fix".into()),
    };
    let out1 = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &s1.event_id,
            "Fix tests".into(),
            proj.clone(),
            dest.clone(),
            TaskMode::Isolated,
            "Starting 1".into(),
        )
        .unwrap();
    let HandoffOutcome::RemoteJob { job_id: j1, .. } = out1 else {
        panic!("expected RemoteJob");
    };
    let saved = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(saved.remote_jobs[0].spend_limit_micros, Some(100_000));
    assert_eq!(vps.host.effective_personal_spent_today(&saved, now()), 100_000);

    // Second job is refused while budget is fully reserved by job 1!
    let err2 = vps.host.commit_resolved_personal_handoff(
        &alfred.id,
        &s2.event_id,
        "Fix docs".into(),
        proj.clone(),
        dest.clone(),
        TaskMode::Isolated,
        "Starting 2".into(),
    );
    assert!(err2.is_err(), "exhausted daily budget must block second remote job");

    // Stopping waiting job 1 cancels it and frees the budget for job 2!
    let (_, settled) = vps.host.stop_remote_job(&alfred.id, &j1).unwrap();
    assert!(settled);
    let out2 = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &s2.event_id,
            "Fix docs".into(),
            proj,
            dest,
            TaskMode::Isolated,
            "Starting 2".into(),
        )
        .unwrap();
    assert!(matches!(out2, HandoffOutcome::RemoteJob { .. }));
}

#[tokio::test]
async fn correction_4_typed_outcome_confirm_duplicate_recovery_and_remembered_dest() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let mac_folder = "/Users/tyler/apex-deck";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "mac",
        "MacBook",
        mac_folder,
        "link-mac-1",
        &"4".repeat(64),
        "macos",
        vec![RemoteProjectInfo {
            workspace_id: "ws-mac".into(),
            cwd: mac_folder.into(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![RemoteThreadInfo {
                id: "remote-room-1".into(),
                title: "UI Polish".into(),
                workers: vec![remote_agent("jigga", "Opussy", true)],
            }],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    // 1. Confirm flow (seen_outside = true -> forces Confirm card -> tap Confirm).
    let sent = vps
        .host
        .personal_send(
            &alfred.id,
            "confirm-remote-1",
            "Have Opussy add tests to UI Polish in apex-deck on my MacBook",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let res = vps
        .host
        .resolve_personal_handoff(&a, &sent.event_id, None, true)
        .unwrap();
    assert!(matches!(res, HandoffResolution::Reply(_)));
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events
                .iter_mut()
                .find(|e| e.id == sent.event_id)
                .unwrap()
                .state = EventState::Done;
            Ok(())
        })
        .unwrap();
    let draft = vps.host.personal_get(&alfred.id).unwrap().pending_handoffs[0].clone();
    assert_eq!(draft.missing, HandoffSlot::Confirm);

    let confirm_input = HandoffSelectInput {
        assistant_id: alfred.id.clone(),
        request_id: "sel-confirm-1".into(),
        draft_id: draft.id.clone(),
        expected_draft_revision: draft.revision,
        slot: HandoffSlot::Confirm,
        selection: HandoffSelection::Confirm,
        owner: None,
    };
    let receipt = vps
        .host
        .personal_handoff_select_impl(confirm_input.clone())
        .unwrap();
    assert!(receipt.task_id.is_none());
    let job_id = receipt.remote_job_id.clone().expect("remote_job_id populated");
    assert!(matches!(
        receipt.outcome,
        Some(HandoffOutcome::RemoteJob { ref job_id, .. }) if job_id == receipt.remote_job_id.as_deref().unwrap()
    ));
    assert!(!receipt.duplicate);
    // Reply was posted as "chat", NOT "delegation_failed", with an AnnouncementReceipt!
    let after = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(after.remote_jobs.len(), 1);
    assert!(vps.host.assistant_tasks.list(None).unwrap().is_empty());
    assert!(after.messages.iter().any(|m| m.kind == "chat" && m.task_id.as_deref() == Some(job_id.as_str())));
    assert!(!after.messages.iter().any(|m| m.kind == "delegation_failed"));
    assert!(after.announcement_receipts.values().any(|r| r.task_id == job_id));

    // Duplicate selection returns same receipt and does NOT create a second job!
    let dup = vps
        .host
        .personal_handoff_select_impl(confirm_input)
        .unwrap();
    assert!(dup.duplicate);
    assert_eq!(dup.remote_job_id.as_deref(), Some(job_id.as_str()));
    assert_eq!(vps.host.personal_get(&alfred.id).unwrap().remote_jobs.len(), 1);

    // 2. Picker Workers completion flow + remembered destination + crash-replay idempotency!
    let proj = ProjectRef {
        host_id: "mac".into(),
        workspace_id: "ws-mac".into(),
        cwd: mac_folder.into(),
    };
    let s2 = vps
        .host
        .personal_send(&alfred.id, "workers-remote-2", "Fix CSS in apex-deck")
        .unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events
                .iter_mut()
                .find(|e| e.id == s2.event_id)
                .unwrap()
                .state = EventState::Done;
            a.pending_handoffs.push(PendingHandoff {
                id: "draft-workers-2".into(),
                revision: 1,
                source_event_id: s2.event_id.clone(),
                original_request: "Fix CSS in apex-deck".into(),
                brief: "Fix CSS".into(),
                mode: TaskMode::ReadOnly,
                project: Some(proj.clone()),
                destination: Some(TaskDestination {
                    thread_id: Some("remote-room-1".into()),
                    workers: vec![],
                    new_thread: false,
                    new_thread_title: None,
                }),
                missing: HandoffSlot::Workers,
                plan: None,
                confirm_required: false,
                selection_event_ids: vec![],
                assistant_id: alfred.id.clone(),
                host_id: "vps".into(),
                created_at_ms: 0,
                updated_at_ms: 0,
            });
            Ok(())
        })
        .unwrap();
    let sel_input = HandoffSelectInput {
        assistant_id: alfred.id.clone(),
        request_id: "sel-workers-2".into(),
        draft_id: "draft-workers-2".into(),
        expected_draft_revision: 1,
        slot: HandoffSlot::Workers,
        selection: HandoffSelection::Workers {
            worker_ids: vec!["jigga".into()],
        },
        owner: None,
    };
    let r2 = vps.host.personal_handoff_select_impl(sel_input.clone()).unwrap();
    let job_id_2 = r2.remote_job_id.clone().expect("remote job id");
    let after2 = vps.host.personal_get(&alfred.id).unwrap();
    assert!(after2.pending_handoffs.is_empty());
    assert_eq!(after2.extra["lastHandoffDestination"]["project"]["hostId"], "mac");
    assert_eq!(after2.extra["lastHandoffDestination"]["destination"]["threadId"], "remote-room-1");

    // Replaying sel-workers-2 immediately returns duplicate without re-running or duplicating!
    let r2_dup = vps.host.personal_handoff_select_impl(sel_input).unwrap();
    assert!(r2_dup.duplicate);
    assert_eq!(r2_dup.remote_job_id.as_deref(), Some(job_id_2.as_str()));
    assert_eq!(vps.host.personal_get(&alfred.id).unwrap().remote_jobs.len(), 2);
}

#[tokio::test]
async fn correction_5_reply_cancel_plain_stop_and_archive_count_remote_jobs() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let folder = "/Users/tyler/repo";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "mac",
        "MacBook",
        folder,
        "link-stop",
        &"5".repeat(64),
        "macos",
        vec![RemoteProjectInfo {
            workspace_id: "ws-1".into(),
            cwd: folder.into(),
            name: "repo".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    let proj = ProjectRef {
        host_id: "mac".into(),
        workspace_id: "ws-1".into(),
        cwd: folder.into(),
    };
    let dest = TaskDestination {
        thread_id: None,
        workers: vec!["jigga".into()],
        new_thread: true,
        new_thread_title: Some("Fix".into()),
    };
    let s1 = vps
        .host
        .personal_send(&alfred.id, "stop-ev-1", "Fix tests in repo")
        .unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events.iter_mut().find(|e| e.id == s1.event_id).unwrap().state = EventState::Done;
            Ok(())
        })
        .unwrap();
    let HandoffOutcome::RemoteJob { job_id: j1, .. } = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &s1.event_id,
            "Fix tests".into(),
            proj.clone(),
            dest.clone(),
            TaskMode::Isolated,
            "Starting".into(),
        )
        .unwrap()
    else {
        panic!("expected RemoteJob");
    };

    // 1. Archiving is BLOCKED while an active RemoteJob exists!
    let rev = vps.host.personal_get(&alfred.id).unwrap().revision;
    let arch_err = vps.host.personal_archive(&alfred.id, rev, true).err().unwrap();
    assert!(arch_err.contains("remote jobs"), "{arch_err}");

    // 2. Stopping the originating reply cancels the unstarted Waiting remote job!
    vps.host
        .personal_reply_cancel(&alfred.id, "cancel-reply-1", &s1.event_id)
        .unwrap();
    let after_cancel = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(after_cancel.remote_jobs[0].id, j1);
    assert_eq!(after_cancel.remote_jobs[0].state, RemoteJobState::Cancelled);

    // Now that the remote job is terminal, archiving succeeds!
    let archived = vps
        .host
        .personal_archive(&alfred.id, after_cancel.revision, true)
        .unwrap()
        .assistant;
    assert!(archived.archived_at.is_some());
    // Restore and unpause for plain "stop" test.
    let restored = vps
        .host
        .personal_archive(&alfred.id, archived.revision, false)
        .unwrap()
        .assistant;
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.paused = false;
            Ok(())
        })
        .unwrap();
    let _ = restored;

    // 3. Plain "stop" stops a single active remote job; with two active remote jobs it asks which!
    let s2 = vps
        .host
        .personal_send(&alfred.id, "stop-ev-2", "Fix lint in repo")
        .unwrap();
    let s3 = vps
        .host
        .personal_send(&alfred.id, "stop-ev-3", "Fix build in repo")
        .unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            for e in &mut a.events {
                e.state = EventState::Done;
            }
            Ok(())
        })
        .unwrap();
    let HandoffOutcome::RemoteJob { job_id: j2, .. } = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &s2.event_id,
            "Fix lint".into(),
            proj.clone(),
            dest.clone(),
            TaskMode::Isolated,
            "Starting 2".into(),
        )
        .unwrap()
    else {
        panic!("expected RemoteJob");
    };
    let HandoffOutcome::RemoteJob { job_id: j3, .. } = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &s3.event_id,
            "Fix build".into(),
            proj,
            dest,
            TaskMode::Isolated,
            "Starting 3".into(),
        )
        .unwrap()
    else {
        panic!("expected RemoteJob");
    };

    // With 2 active remote jobs, plain "stop" asks which task without stopping either!
    let stop_two = vps.host.personal_send(&alfred.id, "plain-stop-2", "stop").unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events.iter_mut().find(|e| e.id == stop_two.event_id).unwrap().state = EventState::Processing;
            Ok(())
        })
        .unwrap();
    let snap = vps.host.personal_get(&alfred.id).unwrap();
    let ev = snap.events.iter().find(|e| e.id == stop_two.event_id).unwrap().clone();
    assert!(vps.host.personal_handoff_human_reply(&snap, &ev, "stop").await.unwrap());
    let after_two = vps.host.personal_get(&alfred.id).unwrap();
    assert!(after_two.messages.last().unwrap().text.contains("Choose which task"));
    assert_eq!(after_two.remote_jobs.iter().filter(|j| j.state == RemoteJobState::Waiting).count(), 2);

    // Explicitly stop j3 via personal_handoff_control_impl -> leaves only j2 active.
    let ctrl = vps
        .host
        .personal_handoff_control_impl(HandoffControlInput {
            assistant_id: alfred.id.clone(),
            request_id: "ctrl-stop-j3".into(),
            task_id: j3.clone(),
            expected_task_revision: 0,
            action: HandoffControlAction::Stop,
            question_id: None,
            expected_question_revision: None,
            destination: None,
            confirmation: None,
        })
        .await
        .unwrap();
    assert_eq!(ctrl.outcome, crate::personal_handoff::ControlOutcome::Stopped);

    // Now with 1 active remote job (j2), plain "stop" cancels j2!
    let stop_one = vps.host.personal_send(&alfred.id, "plain-stop-1", "stop").unwrap();
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events.iter_mut().find(|e| e.id == stop_one.event_id).unwrap().state = EventState::Processing;
            Ok(())
        })
        .unwrap();
    let snap = vps.host.personal_get(&alfred.id).unwrap();
    let ev = snap.events.iter().find(|e| e.id == stop_one.event_id).unwrap().clone();
    assert!(vps.host.personal_handoff_human_reply(&snap, &ev, "stop").await.unwrap());
    let final_state = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(
        final_state.remote_jobs.iter().find(|j| j.id == j2).unwrap().state,
        RemoteJobState::Cancelled
    );
}

#[tokio::test]
async fn correction_7_machine_choice_resolved_against_all_candidates_before_admitting() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let pc_dir = r"C:\Users\Tyler\apex-deck";
    let mac_dir = "/Users/tyler/apex-deck";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "pc",
        "PC",
        pc_dir,
        "link-pc",
        &"6".repeat(64),
        "windows",
        vec![RemoteProjectInfo {
            workspace_id: "ws-shared".into(),
            cwd: pc_dir.into(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "mac",
        "MacBook",
        mac_dir,
        "link-mac",
        &"7".repeat(64),
        "macos",
        vec![RemoteProjectInfo {
            workspace_id: "ws-shared".into(),
            cwd: mac_dir.into(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    // 1. "In apex-deck" with same project on PC and MacBook asks which machine and admits NOTHING!
    let s1 = vps
        .host
        .personal_send(
            &alfred.id,
            "ambig-1",
            "Have Opussy fix tests in apex-deck in a new thread called FixTests",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let r1 = vps
        .host
        .resolve_personal_handoff(&a, &s1.event_id, None, false)
        .unwrap();
    let HandoffResolution::Reply(question) = r1 else {
        panic!("expected machine disambiguation question, not immediate start");
    };
    assert!(question.contains("PC") && question.contains("MacBook"), "{question}");
    assert!(vps.host.personal_get(&alfred.id).unwrap().remote_jobs.is_empty());

    // Answering "MacBook" in follow-up settles directly onto mac's apex-deck!
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.events.iter_mut().find(|e| e.id == s1.event_id).unwrap().state = EventState::Done;
            Ok(())
        })
        .unwrap();
    let ans = vps.host.personal_send(&alfred.id, "ambig-ans", "MacBook").unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let follow = vps
        .host
        .personal_handoff_follow_up(&a, &ans.event_id, "MacBook")
        .unwrap();
    assert!(follow.is_some());
    let after = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(after.remote_jobs.len(), 1);
    assert_eq!(after.remote_jobs[0].host_id, "mac");
    assert_eq!(after.remote_jobs[0].project.cwd, mac_dir);

    // 2. "In apex-deck on my MacBook" resolves directly without asking!
    let s2 = vps
        .host
        .personal_send(
            &alfred.id,
            "direct-mac",
            "Have Opussy fix tests in apex-deck on my MacBook in a new thread called MacTests",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let r2 = vps
        .host
        .resolve_personal_handoff(&a, &s2.event_id, None, false)
        .unwrap();
    let HandoffResolution::Start { project, .. } = r2 else {
        panic!("expected direct start when MacBook is named");
    };
    assert_eq!(project.host_id, "mac");

    // 3. "on my laptop" counts ONLY when exactly 1 Mac is linked.
    let s3 = vps
        .host
        .personal_send(
            &alfred.id,
            "laptop-one-mac",
            "Have Opussy fix tests in apex-deck on my laptop in a new thread called LapTests",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let r3 = vps
        .host
        .resolve_personal_handoff(&a, &s3.event_id, None, false)
        .unwrap();
    let HandoffResolution::Start { project: p3, .. } = r3 else {
        panic!("expected laptop to pick the sole MacBook");
    };
    assert_eq!(p3.host_id, "mac");

    // Link a second Mac: "laptop" must NO LONGER pick either Mac!
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "mac2",
        "Studio Mac",
        "/Users/tyler/apex-deck-2",
        "link-mac-2",
        &"8".repeat(64),
        "macos",
        vec![RemoteProjectInfo {
            workspace_id: "ws-shared".into(),
            cwd: "/Users/tyler/apex-deck-2".into(),
            name: "apex-deck".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );
    let s4 = vps
        .host
        .personal_send(
            &alfred.id,
            "laptop-two-macs",
            "Have Opussy fix tests in apex-deck on my laptop in a new thread called Lap2",
        )
        .unwrap();
    let a = vps.host.personal_get(&alfred.id).unwrap();
    let r4 = vps
        .host
        .resolve_personal_handoff(&a, &s4.event_id, None, false)
        .unwrap();
    assert!(
        matches!(r4, HandoffResolution::Reply(ref q) if q.contains("Which machine")),
        "with two Macs linked, 'laptop' must not pick one silently: {r4:?}"
    );

    // 4. Multi-delegation batch pre-check rejects ALL jobs if machine is ambiguous!
    let batch_err = vps.host.check_multi_delegation_machine_choice(
        &a,
        &s1.event_id,
        &[
            ProjectRef {
                host_id: "pc".into(),
                workspace_id: "ws-shared".into(),
                cwd: pc_dir.into(),
            },
            ProjectRef {
                host_id: "mac".into(),
                workspace_id: "ws-shared".into(),
                cwd: mac_dir.into(),
            },
        ],
    );
    assert!(
        batch_err.is_err(),
        "multi-delegation must refuse ambiguous machine before admitting any job"
    );
}

#[test]
fn correction_8_machine_revision_kept_separate_from_result_and_question_receipts() {
    let mut job = RemoteJob::new(NewRemoteJob {
        id: "job-rev-1".into(),
        link_id: "link-1".into(),
        host_id: "mac".into(),
        project: ProjectRef {
            host_id: "mac".into(),
            workspace_id: "ws-1".into(),
            cwd: "/Users/tyler/repo".into(),
        },
        source_event_id: "pe-1".into(),
        delegation_id: "pe-1:0".into(),
        announcement_id: "ann-1".into(),
        original_request: "Fix tests".into(),
        brief: "Fix tests".into(),
        destination: TaskDestination {
            thread_id: None,
            workers: vec!["jigga".into()],
            new_thread: true,
            new_thread_title: Some("Tests".into()),
        },
        mode: TaskMode::Isolated,
        review_criteria: vec![],
        ceiling: AlfredCeiling::default(),
        budget_day: None,
        spend_limit_micros: None,
        created_at: 1_000,
    });
    job.mark_sent(1_100).unwrap();

    // Advance latest state revision to 5.
    assert!(job
        .apply_status_update(RemoteStatusUpdate {
            revision: 5,
            state: RemoteJobState::Accepted,
            machine_task_id: Some("task-1".into()),
            thread_id: Some("room-1".into()),
            run_id: Some("run-2".into()),
            machine_status: Some(TaskStatus::Running),
            accepted_at: Some(1_200),
            refusal_reason: None,
            reported_cost_micros: None,
            unknown_cost_turns: None,
        })
        .unwrap());
    assert_eq!(job.machine_revision, 5);

    // Older status snapshot (revision 3) is ignored!
    assert!(!job
        .apply_status_update(RemoteStatusUpdate {
            revision: 3,
            state: RemoteJobState::Accepted,
            machine_task_id: Some("task-1".into()),
            thread_id: Some("room-1".into()),
            run_id: Some("run-1".into()),
            machine_status: Some(TaskStatus::Queued),
            accepted_at: Some(1_200),
            refusal_reason: None,
            reported_cost_micros: None,
            unknown_cost_turns: None,
        })
        .unwrap());
    assert_eq!(job.run_id.as_deref(), Some("run-2"));
    assert_eq!(job.machine_status, Some(TaskStatus::Running));

    // Older-numbered result and question receipts STILL deliver once,
    // completely independent of `machine_revision`!
    assert!(job.record_result_receipt("run-1:rev-2", Some(1_200)).unwrap());
    assert!(!job.record_result_receipt("run-1:rev-2", Some(1_200)).unwrap());
    assert!(job.record_question_receipt("q-1:rev-2", Some(1_200)).unwrap());
    assert!(!job.record_question_receipt("q-1:rev-2", Some(1_200)).unwrap());
    assert_eq!(job.machine_revision, 5);
}

#[tokio::test]
async fn recovery_only_tightens_frozen_ceiling_and_unlink_settles_jobs() {
    let vps = TestHost::new("vps");
    let alfred = vps.create_assistant("Alfred", "full");
    let folder = "/Users/tyler/repo";
    attach_remote_project(
        &vps.host,
        &alfred.id,
        "mac",
        "MacBook",
        folder,
        "link-tighten",
        &"9".repeat(64),
        "macos",
        vec![RemoteProjectInfo {
            workspace_id: "ws-1".into(),
            cwd: folder.into(),
            name: "repo".into(),
            tools: RemoteProjectTools::Full,
            threads: vec![],
            agents: vec![remote_agent("jigga", "Opussy", true)],
        }],
    );

    // Freeze a remote delegation while Alfred is Full with $1.00 budget, then drop
    // Alfred to Ask and $0.25 budget BEFORE recovery runs!
    let proj = ProjectRef {
        host_id: "mac".into(),
        workspace_id: "ws-1".into(),
        cwd: folder.into(),
    };
    let sent = vps
        .host
        .personal_send(&alfred.id, "recover-tighten", "Fix tests in repo")
        .unwrap();
    let reference = AssistantRef {
        host_id: "vps".into(),
        assistant_id: alfred.id.clone(),
    };
    let delegation_id = format!("{}:0", sent.event_id);
    let request_id = crate::assistant_delegation::delegation_request_id(&reference, &delegation_id);
    let frozen_ceiling = AlfredCeiling {
        auto_start: true,
        read_only: false,
        local_only: false,
        allowed_endpoints: None,
        max_workers: 1,
        allowed_workers: vec!["jigga".into()],
        daily_limit_micros: Some(1_000_000),
        spend_limit_micros: Some(1_000_000),
        budget_day: Some(vps.host.personal_get(&alfred.id).unwrap().local_day_start(now())),
        unknown_cost_ok: true,
    };
    let saved_reply = crate::personal::PreparedPersonalReply {
        reply: "Starting remote job.".into(),
        step_count: None,
        next_steps: vec![],
        cost: crate::personal::CostEntry {
            at: now(),
            purpose: "handoff".into(),
            kind: "text".into(),
            source: crate::personal::CostSource::Reported,
            micros: Some(0),
            input_tokens: None,
            output_tokens: None,
            bytes_out: 0,
            endpoint: String::new(),
        },
        remember: vec![],
        forget: vec![],
        helpers: vec![],
        delegations: vec![crate::personal::FrozenDelegation {
            delegation_id,
            request_id: request_id.clone(),
            brief: "Fix tests".into(),
            destination: TaskDestination {
                thread_id: None,
                workers: vec!["jigga".into()],
                new_thread: true,
                new_thread_title: Some("Fix".into()),
            },
            mode: TaskMode::Isolated,
            review_criteria: vec![],
            project: proj.clone(),
            announcement_id: format!("ann-{}:0", sent.event_id),
            owner: TaskOwner {
                workspace_id: "ws-1".into(),
                cwd: folder.into(),
                host_id: "mac".into(),
                conversation_id: "remote-ws-1".into(),
            },
            revision: 1,
            standing_allowed: true,
            human_confirmed: true,
            remote: Some(FrozenRemoteDelegation {
                link_id: "link-tighten".into(),
                ceiling: frozen_ceiling,
            }),
        }],
        proposed_task: None,
        proposed_schedule: None,
        screen: false,
        outside: false,
        delegated_request_ids: vec![request_id.clone()],
        handoff_failed: false,
        read_outside: false,
        needs_ok: false,
        waiting_reply: String::new(),
        dropped_notice: String::new(),
    };
    // Lower Alfred to Ask and $0.25 budget BEFORE recovery finishes.
    vps.host
        .change_assistant(&alfred.id, |a| {
            a.profile.as_mut().unwrap().access = apex_core::Access::Ask;
            a.budget.daily_limit_micros = Some(250_000);
            let ev = a.events.iter_mut().find(|e| e.id == sent.event_id).unwrap();
            ev.state = EventState::Processing;
            ev.saved_reply = Some(saved_reply);
            Ok(())
        })
        .unwrap();

    // Recovery runs via commit_resolved_personal_handoff (which replays saved_reply).
    let outcome = vps
        .host
        .commit_resolved_personal_handoff(
            &alfred.id,
            &sent.event_id,
            "Fix tests".into(),
            proj,
            TaskDestination {
                thread_id: None,
                workers: vec!["jigga".into()],
                new_thread: true,
                new_thread_title: Some("Fix".into()),
            },
            TaskMode::Isolated,
            "Starting remote job.".into(),
        )
        .unwrap();
    assert!(matches!(outcome, HandoffOutcome::RemoteJob { ref job_id, .. } if *job_id == request_id));
    let saved = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(saved.remote_jobs.len(), 1);
    let job = &saved.remote_jobs[0];
    assert!(!job.ceiling.auto_start, "recovery must tighten auto_start from Full to Ask");
    assert_eq!(job.spend_limit_micros, Some(250_000), "recovery must tighten spend_limit_micros");

    // Unlinking the machine on Alfred's host settles waiting remote jobs cleanly!
    vps.host.personal_machine_unlink(&alfred.id, "mac").unwrap();
    let after_unlink = vps.host.personal_get(&alfred.id).unwrap();
    assert_eq!(after_unlink.remote_jobs[0].state, RemoteJobState::Cancelled);
}
