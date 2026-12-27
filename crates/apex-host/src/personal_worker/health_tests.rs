use super::*;
use health::{PersonalBlock, PersonalProviderStatus as Provider, PersonalWorkerStatus as Worker};
use serde_json::json;

#[tokio::test]
async fn worker_health_requires_a_running_worker_and_a_real_call() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    let status = || f.host.personal_worker_health(&f.id).unwrap();
    let cmd = crate::Command::from_json(json!({
        "cmd":"personal_worker_health", "args":{"assistantId":f.id}
    }))
    .unwrap();
    assert_eq!(
        f.host.call(cmd).await.unwrap(),
        json!({
            "worker":"unavailable", "lastTickAt":null, "provider":"unverified", "blockedReason":"workerUnavailable"
        })
    );
    assert!(f.host.personal_worker_health("unknown").is_err());
    f.host.start_personal_worker_with(fake.tools()).unwrap();
    f.until("first tick", |_| status().worker == Worker::Ready)
        .await;
    assert!(status().last_tick_at.is_some());
    assert_eq!(status().blocked_reason, None);
    assert_eq!(status().provider, Provider::Unverified);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 0);

    fake.replies
        .lock()
        .unwrap()
        .extend((0..MAX_EVENT_ATTEMPTS).map(|_| Err("private failure details".into())));
    let request = f.host.personal_send(&f.id, "failed", "hello").unwrap();
    f.until("failed provider", |a| {
        a.events
            .iter()
            .any(|e| e.id == request.event_id && e.state == EventState::Failed)
    })
    .await;
    let failed = status();
    assert_eq!(
        serde_json::to_value(&failed).unwrap(),
        json!({
            "worker":"ready", "lastTickAt":failed.last_tick_at, "provider":"failed", "blockedReason":"providerFailed"
        })
    );
    let recovered = f.host.personal_send(&f.id, "success", "hi again").unwrap();
    f.until("provider recovered", |a| {
        a.events
            .iter()
            .any(|e| e.id == recovered.event_id && e.state == EventState::Done)
    })
    .await;
    assert_eq!(status().provider, Provider::Succeeded);
    assert_eq!(status().blocked_reason, None);

    f.host
        .personal_worker
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .abort();
    tokio::time::timeout(Duration::from_secs(2), async {
        while status().worker != Worker::Unavailable {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        status().blocked_reason,
        Some(PersonalBlock::WorkerUnavailable)
    );
    f.host.start_personal_worker_with(fake.tools()).unwrap();
    f.until("new worker tick", |_| status().worker == Worker::Ready)
        .await;
    assert_eq!(status().provider, Provider::Unverified);
}

#[tokio::test]
async fn worker_health_scopes_results_to_current_profile_and_assistant() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    let status = || f.host.personal_worker_health(&f.id).unwrap();
    let profile = f.get().profile.unwrap();
    let other = f
        .host
        .personal_create(CreateInput {
            name: "Other".into(),
            style: String::new(),
            folder: f.root.join("other").to_string_lossy().into(),
            profile,
            workspace_version: None,
            look: None,
            projects: None,
            avatar_draft_id: None,
            avatar_generation_id: None,
            avatar_asset_id: None,
        })
        .unwrap();
    f.host.start_personal_worker_with(fake.tools()).unwrap();
    let first = f.host.personal_send(&f.id, "first", "hello").unwrap();
    f.until("first reply", |a| {
        a.events
            .iter()
            .any(|e| e.id == first.event_id && e.state == EventState::Done)
    })
    .await;
    assert_eq!(status().provider, Provider::Succeeded);
    assert_eq!(
        f.host.personal_worker_health(&other.id).unwrap().provider,
        Provider::Unverified
    );
    f.host
        .change_assistant(&f.id, |a| {
            a.profile.as_mut().unwrap().backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            Ok(())
        })
        .unwrap();
    assert_eq!(status().provider, Provider::Unverified);
    f.host
        .change_assistant(&f.id, |a| {
            a.profile = None;
            Ok(())
        })
        .unwrap();
    assert_eq!(status().provider, Provider::Unconfigured);
    assert_eq!(
        status().blocked_reason,
        Some(PersonalBlock::ProviderMissing)
    );
    f.host
        .change_assistant(&f.id, |a| {
            a.paused = true;
            Ok(())
        })
        .unwrap();
    assert_eq!(status().blocked_reason, Some(PersonalBlock::Paused));
    f.host
        .change_assistant(&f.id, |a| {
            a.archived_at = Some(now());
            Ok(())
        })
        .unwrap();
    assert_eq!(status().blocked_reason, Some(PersonalBlock::Archived));
}

#[tokio::test]
async fn worker_health_rechecks_provider_policy_after_a_successful_call() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    f.host
        .change_assistant(&f.id, |a| {
            a.profile.as_mut().unwrap().backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            Ok(())
        })
        .unwrap();
    f.host.start_personal_worker_with(fake.tools()).unwrap();
    let sent = f.host.personal_send(&f.id, "first", "hello").unwrap();
    f.until("first reply", |a| {
        a.events
            .iter()
            .any(|e| e.id == sent.event_id && e.state == EventState::Done)
    })
    .await;
    let status = || f.host.personal_worker_health(&f.id).unwrap();
    assert_eq!(status().provider, Provider::Succeeded);
    assert_eq!(status().blocked_reason, None);
    for (local_only, endpoints) in [(true, vec![]), (false, vec!["other.example".into()])] {
        f.host
            .change_assistant(&f.id, |a| {
                a.privacy.local_only = local_only;
                a.privacy.allowed_endpoints = endpoints;
                Ok(())
            })
            .unwrap();
        let blocked = status();
        assert_eq!(
            serde_json::to_value(&blocked).unwrap(),
            json!({
                "worker":"ready", "lastTickAt":blocked.last_tick_at,
                "provider":"succeeded", "blockedReason":"providerPolicyBlocked"
            })
        );
    }
    f.host
        .change_assistant(&f.id, |a| {
            a.privacy.allowed_endpoints.clear();
            Ok(())
        })
        .unwrap();
    assert_eq!(status().blocked_reason, None);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}
