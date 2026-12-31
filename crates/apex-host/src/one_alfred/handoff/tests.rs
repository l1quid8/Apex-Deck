use super::*;
use crate::personal::{tests::delivery_machine, Fact, FactKind, PersonalAssistantView};
use crate::HostPaths;

fn route(src: &str, dst: &str, key: u8) -> Handoff {
    Handoff::new(
        [1; 16],
        [key; 32],
        [3; 32],
        src.into(),
        dst.into(),
        "api.openai.com".into(),
    )
    .unwrap()
}

fn reopen(root: &std::path::Path) -> std::sync::Arc<Host> {
    Host::new(
        HostPaths {
            data: root.to_owned(),
            downloads: None,
        },
        tokio::runtime::Handle::current(),
    )
}

fn memory(id: &str, text: &str, at: u64) -> Fact {
    Fact {
        id: id.into(),
        text: text.into(),
        kind: FactKind::Fact,
        explicit: true,
        confidence: 100,
        source: Default::default(),
        created_at: at,
        expires_at: None,
        deleted_at: None,
        superseded_by: None,
        legacy: None,
    }
}

#[tokio::test]
async fn lost_done_and_new_messages_do_not_create_a_second_owner() {
    let (source, sdir, s) = delivery_machine("handoff-source");
    let (home, hdir, h) = delivery_machine("handoff-home");
    let path = route(&s, &h, 2);
    source.personal_send(&s, "user-1", "yes").unwrap();
    let turn = path.leave(&source).unwrap();
    assert!(path.seal(&source, turn, true).is_err());
    assert!(path.seal(&source, turn + 1, false).is_err());
    let copy = path.seal(&source, turn, false).unwrap();
    let original = home.personal_get(&h).unwrap();
    path.install(&home, &copy).unwrap();
    source.personal_send(&s, "user-2", "still here?").unwrap();
    drop(home);
    drop(source);
    let home = reopen(&hdir);
    let source = reopen(&sdir);
    source.personal_recover().unwrap();
    let resend = path.seal(&source, turn, false).unwrap();
    assert_eq!(resend.0.manifest, copy.0.manifest);
    assert!(
        source
            .personal_send(&s, "user-2", "still here?")
            .unwrap()
            .duplicate
    );
    let done = path.install(&home, &resend).unwrap();
    assert!(route(&s, &h, 4).joined(&source, &done).is_err());
    path.joined(&source, &done).unwrap();
    path.joined(&source, &done).unwrap();
    let tools = crate::personal_worker::WorkerTools {
        reason: std::sync::Arc::new(|_, _, _| panic!("source invoked the model")),
        execute: std::sync::Arc::new(|_, _| panic!("source ran imported work")),
        tool: std::sync::Arc::new(|_| None),
    };
    assert!(source
        .personal_claim(&tools, &Default::default(), 4, 4)
        .unwrap()
        .is_empty());
    let old = source.personal_get(&s).unwrap();
    assert!(quiet(&old) && !may_finish(&old));
    assert!(old.events.iter().all(|e| e.state == EventState::Received));
    let after = home.personal_get(&h).unwrap();
    assert_eq!(after.events, original.events);
    assert_eq!(after.messages, original.messages);
    assert_eq!(after.profile, original.profile);
    assert_eq!(imports(&after).unwrap().len(), 1);
    assert!(!PersonalAssistantView::from(&after)
        .extra
        .contains_key(IMPORTS));
    assert!(!PersonalAssistantView::from(&old).extra.contains_key(SOURCE));
    assert!(page(&home, &h, 0, 10, || Err("revoked".into())).is_err());
    let shown = page(&home, &h, 0, 10, || Ok(())).unwrap();
    assert_eq!(
        shown
            .quotes
            .iter()
            .filter(|r| matches!(r,History::Quote{text,..} if text=="yes"))
            .count(),
        1
    );
    assert!(shown
        .quotes
        .iter()
        .all(|r| !matches!(r, History::Waiting { .. })));
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn interrupted_actions_stay_local_without_requeue_or_old_authority() {
    let (source, sdir, s) = delivery_machine("handoff-interrupted");
    let path = route(&s, "home", 2);
    source.personal_send(&s, "user-1", "do this once").unwrap();
    source
        .change_assistant(&s, |a| {
            a.events[0].state = EventState::Processing;
            a.events[0].computer_started = true;
            Ok(())
        })
        .unwrap();
    let turn = path.leave(&source).unwrap();
    assert!(path.seal(&source, turn, false).is_err());
    drop(source);
    let source = reopen(&sdir);
    source.personal_recover().unwrap();
    source
        .change_assistant(&s, |a| {
            assert_eq!(a.events[0].state, EventState::Processing);
            save(
                a,
                State::Leaving {
                    route: path.pins.clone(),
                    turn,
                    until: 0,
                },
            )
        })
        .unwrap();
    let copy = path.seal(&source, turn, false).unwrap();
    assert!(copy
        .0
        .rows
        .iter()
        .any(|r| matches!(r, History::Interrupted { .. })));
    assert!(!copy
        .0
        .rows
        .iter()
        .any(|r| matches!(r, History::Waiting { .. })));
    assert!(!may_finish(&source.personal_get(&s).unwrap()));
    drop(source);
    std::fs::remove_dir_all(sdir).unwrap();
}

#[tokio::test]
async fn private_assistants_changed_data_and_disallowed_providers_fail_closed() {
    let (source, sdir, s) = delivery_machine("handoff-private");
    let (home, hdir, h) = delivery_machine("handoff-model");
    let path = route(&s, &h, 2);
    source
        .change_assistant(&s, |a| {
            a.privacy.local_only = true;
            Ok(())
        })
        .unwrap();
    assert!(path.leave(&source).is_err());
    assert!(!quiet(&source.personal_get(&s).unwrap()));
    source
        .change_assistant(&s, |a| {
            a.privacy.local_only = false;
            a.privacy.allowed_endpoints = vec!["elsewhere.invalid".into()];
            Ok(())
        })
        .unwrap();
    assert!(path.leave(&source).is_err());
    assert!(!quiet(&source.personal_get(&s).unwrap()));
    source
        .change_assistant(&s, |a| {
            a.privacy.allowed_endpoints = vec!["api.openai.com".into()];
            Ok(())
        })
        .unwrap();
    let turn = path.leave(&source).unwrap();
    let mut copy = path.seal(&source, turn, false).unwrap();
    copy.0.manifest.allowed.clear();
    assert!(path.install(&home, &copy).is_err());
    copy.0.rows.clear();
    assert!(path.install(&home, &copy).is_err());
    assert!(imports(&home.personal_get(&h).unwrap()).unwrap().is_empty());
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn collisions_and_expired_facts_do_not_hide_disagreement_or_widen_privacy() {
    let (home, hdir, h) = delivery_machine("handoff-index");
    home.change_assistant(&h, |a| {
        a.privacy.allowed_endpoints = vec!["api.openai.com".into(), "other.invalid".into()];
        Ok(())
    })
    .unwrap();
    for key in [4, 5] {
        let (source, sdir, s) = delivery_machine(&format!("handoff-index-{key}"));
        let path = route(&s, &h, key);
        source
            .change_assistant(&s, |a| {
                a.privacy.allowed_endpoints = vec!["API.OPENAI.COM".into()];
                a.facts.push(memory("f1", "same", key as u64));
                a.facts.push(memory(
                    "f2",
                    if key == 4 { "tea" } else { "coffee" },
                    key as u64 + 10,
                ));
                let mut gone = memory("f3", "expired", 1);
                gone.expires_at = Some(2);
                a.facts.push(gone);
                Ok(())
            })
            .unwrap();
        let copy = path
            .seal(&source, path.leave(&source).unwrap(), false)
            .unwrap();
        path.install(&home, &copy).unwrap();
        drop(source);
        std::fs::remove_dir_all(sdir).unwrap();
    }
    assert!(home
        .change_assistant(&h, |a| {
            a.privacy.allowed_endpoints.clear();
            Ok(())
        })
        .is_err());
    let after = home.personal_get(&h).unwrap();
    assert_eq!(after.privacy.allowed_endpoints, vec!["api.openai.com"]);
    let shown = page(&home, &h, 0, 10, || Ok(())).unwrap();
    assert_eq!(
        shown
            .memories
            .iter()
            .filter_map(|row| match row {
                History::Memory { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec!["coffee", "tea", "same"]
    );
    assert_eq!(shown.quotes.len(), 2);
    assert_ne!(shown.quotes[0], shown.quotes[1]);
    assert_eq!(
        page(&home, &h, 1, 1, || Ok(())).unwrap().memories,
        shown.memories[1..2]
    );
    drop(home);
    std::fs::remove_dir_all(hdir).unwrap();
}
