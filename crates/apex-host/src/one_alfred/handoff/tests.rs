use super::*;
use crate::personal::{tests::delivery_machine, Fact, FactKind, PersonalAssistantView};
use crate::HostPaths;
use apex_provenance::{alfred_membership::roster::signing_identity, new_key, sign};

fn route(src: &str, dst: &str, key: u8) -> Handoff {
    Handoff::new(
        [1; 16],
        [9; 16],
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
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut channel = Channel::fixture([5; 32], |_, _, _| Ok(()));
    source.personal_send(&s, "user-1", "yes").unwrap();
    let turn = path.begin(&source, &mut channel).unwrap();
    assert!(path.seal(&source, turn, true).is_err());
    assert!(path.seal(&source, turn + 1, false).is_err());
    let copy = path.seal(&source, turn, false).unwrap();
    let original = home.personal_get(&h).unwrap();
    let first = path
        .send(&source, turn, false, &mut channel, |doc| {
            sign(&service, doc)
        })
        .unwrap()
        .unwrap();
    let lost = path
        .receive(&home, &first, &mut channel, |doc| sign(&home_key, doc))
        .unwrap();
    source.personal_send(&s, "user-2", "still here?").unwrap();
    drop(home);
    drop(source);
    let home = reopen(&hdir);
    let source = reopen(&sdir);
    source.personal_recover().unwrap();
    let resend = path.seal(&source, turn, false).unwrap();
    assert_eq!(resend.manifest, copy.manifest);
    assert!(
        source
            .personal_send(&s, "user-2", "still here?")
            .unwrap()
            .duplicate
    );
    let mut channel = Channel::fixture([6; 32], |_, _, _| Ok(()));
    assert_eq!(path.begin(&source, &mut channel).unwrap(), turn);
    assert!(path.confirm(&source, &lost, &mut channel).is_err());
    assert!(path
        .receive(&home, &first, &mut channel, |_| panic!(
            "stale request signed"
        ))
        .is_err());
    let second = path
        .send(&source, turn, false, &mut channel, |doc| {
            sign(&service, doc)
        })
        .unwrap()
        .unwrap();
    let done = path
        .receive(&home, &second, &mut channel, |doc| sign(&home_key, doc))
        .unwrap();
    assert!(route(&s, &h, 4)
        .confirm(&source, &done, &mut channel)
        .is_err());
    path.confirm(&source, &done, &mut channel).unwrap();
    path.confirm(&source, &done, &mut channel).unwrap();
    assert_eq!(
        joined_route(&source.personal_get(&s).unwrap()).unwrap(),
        path.pins
    );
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
    assert!(page(&home, &h, 0, 10, |_, _| Err("revoked".into())).is_err());
    let shown = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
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
        .rows
        .iter()
        .any(|r| matches!(r, History::Interrupted { .. })));
    assert!(!copy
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
    copy.manifest.allowed.clear();
    assert!(path.install(&home, &copy).is_err());
    copy.rows.clear();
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
    let shown = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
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
        page(&home, &h, 1, 1, |_, _| Ok(())).unwrap().memories,
        shown.memories[1..2]
    );
    drop(home);
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn only_a_signed_exact_commit_can_finish_the_turn() {
    let (source, sdir, s) = delivery_machine("handoff-exact-source");
    let (home, hdir, h) = delivery_machine("handoff-exact-home");
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut denied = Channel::fixture([5; 32], |_, _, _| Err("revoked".into()));
    assert!(path.begin(&source, &mut denied).is_err());
    assert!(!quiet(&source.personal_get(&s).unwrap()));
    let mut channel = Channel::fixture([5; 32], |_, pins, binding| {
        assert_eq!(pins.agreement, [9; 16]);
        assert_eq!(binding, [5; 32]);
        Ok(())
    });
    let turn = path.begin(&source, &mut channel).unwrap();
    assert!(path
        .send(&source, turn, false, &mut channel, |doc| sign(
            &home_key, doc
        ))
        .is_err());
    assert!(path
        .send(&source, turn, false, &mut channel, |doc| {
            source.change_assistant(&s, |a| {
                a.privacy.local_only = true;
                Ok(())
            })?;
            sign(&service, doc)
        })
        .is_err());
    source
        .change_assistant(&s, |a| {
            a.privacy.local_only = false;
            Ok(())
        })
        .unwrap();
    let bytes = path
        .send(&source, turn, false, &mut channel, |doc| {
            sign(&service, doc)
        })
        .unwrap()
        .unwrap();
    assert!(path
        .receive(&home, &bytes, &mut denied, |_| panic!(
            "unverified copy signed"
        ))
        .is_err());
    let mut changed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    changed["body"]["Final"]["manifest"]["through_event"] = serde_json::json!(42);
    assert!(path
        .receive(
            &home,
            &serde_json::to_vec(&changed).unwrap(),
            &mut channel,
            |_| panic!("changed copy signed")
        )
        .is_err());
    let mut wrong = Handoff {
        pins: path.pins.clone(),
    };
    wrong.pins.model = "elsewhere.invalid".into();
    assert!(wrong
        .receive(&home, &bytes, &mut channel, |_| panic!(
            "wrong model signed"
        ))
        .is_err());
    assert!(imports(&home.personal_get(&h).unwrap()).unwrap().is_empty());
    assert!(page(&home, &h, 0, 10, |_, _| panic!("empty index accepted")).is_err());
    assert!(path
        .receive(&home, &bytes, &mut channel, |_| {
            assert_eq!(imports(&home.personal_get(&h)?)?.len(), 1);
            Err("lost receipt after commit".into())
        })
        .is_err());
    let receipt = path
        .receive(&home, &bytes, &mut channel, |doc| sign(&home_key, doc))
        .unwrap();
    let signed: apex_provenance::Signed = serde_json::from_slice(&receipt).unwrap();
    let mut wrong = apex_provenance::verify(&path.pins.home, &signed).unwrap();
    wrong["seal"] = serde_json::json!([0]);
    let wrong = serde_json::to_vec(&sign(&home_key, &wrong).unwrap()).unwrap();
    assert!(path.confirm(&source, &wrong, &mut channel).is_err());
    assert!(path.confirm(&source, &receipt, &mut denied).is_err());
    assert!(joined_route(&source.personal_get(&s).unwrap()).is_err());
    path.confirm(&source, &receipt, &mut channel).unwrap();
    let shown = page(&home, &h, 0, 10, |alfred, key| {
        assert_eq!((alfred, key), (path.pins.alfred, path.pins.home));
        Ok(())
    })
    .unwrap();
    shown.with_current(&home, &h, || Ok(())).unwrap();
    home.change_assistant(&h, |a| {
        a.privacy.local_only = true;
        Ok(())
    })
    .unwrap();
    assert!(shown
        .with_current::<()>(&home, &h, || panic!("sent private page"))
        .is_err());
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn lost_line_receipt_replays_the_same_quote_without_creating_work() {
    let (source, sdir, s) = delivery_machine("handoff-lines-source");
    let (home, hdir, h) = delivery_machine("handoff-lines-home");
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut channel = Channel::fixture([5; 32], |_, _, _| Ok(()));
    let turn = path.begin(&source, &mut channel).unwrap();
    let send = |src: &Host, ch: &mut Channel<'_>| {
        path.send(src, turn, false, ch, |doc| sign(&service, doc))
            .unwrap()
    };
    let receive = |dst: &Host, bytes: &[u8], ch: &mut Channel<'_>| {
        path.receive(dst, bytes, ch, |doc| sign(&home_key, doc))
            .unwrap()
    };
    let final_copy = send(&source, &mut channel).unwrap();
    for id in [
        "attempted",
        "pending",
        "approved",
        "held",
        "voice:now",
        "sendblue:external",
        "admin",
        "computer",
    ] {
        source.personal_send(&s, id, "keep local").unwrap();
    }
    source
        .change_assistant(&s, |a| {
            a.events[0].attempts = 1;
            a.events[1].state = EventState::Processing;
            a.events[2].spend_approved = true;
            a.events[3].state = EventState::Held;
            a.events[6].admin_started = true;
            a.events[7].computer_started = true;
            Ok(())
        })
        .unwrap();
    source.personal_send(&s, "line", "yes").unwrap();
    source
        .change_assistant(&s, |a| {
            assert_eq!(a.events[8].id, "pe-9");
            a.events[8].received_at = a.created_at + 1;
            Ok(())
        })
        .unwrap();
    let done = receive(&home, &final_copy, &mut channel);
    path.confirm(&source, &done, &mut channel).unwrap();
    let line = send(&source, &mut channel).unwrap();
    let mut changed: serde_json::Value = serde_json::from_slice(&line).unwrap();
    changed["body"]["Line"]["text"] = serde_json::json!("no");
    assert!(path
        .receive(
            &home,
            &serde_json::to_vec(&changed).unwrap(),
            &mut channel,
            |_| panic!("changed text signed")
        )
        .is_err());
    let lost = receive(&home, &line, &mut channel);
    source.personal_send(&s, "next", "next question").unwrap();
    source
        .change_assistant(&s, |a| {
            assert_eq!(a.events[9].id, "pe-10");
            a.events[9].received_at = a.events[8].received_at;
            Ok(())
        })
        .unwrap();
    drop((home, source));
    let source = reopen(&sdir);
    let home = reopen(&hdir);
    source.personal_recover().unwrap();
    assert_eq!(path.begin(&source, &mut channel).unwrap(), turn);
    let mut channel = Channel::fixture([6; 32], |_, _, _| Ok(()));
    assert!(path.confirm(&source, &lost, &mut channel).is_err());
    let retry = send(&source, &mut channel).unwrap();
    let receipt = receive(&home, &retry, &mut channel);
    path.confirm(&source, &receipt, &mut channel).unwrap();
    let next = send(&source, &mut channel).unwrap();
    path.confirm(&source, &receipt, &mut channel).unwrap();
    assert_eq!(send(&source, &mut channel).unwrap(), next);
    let receipt = receive(&home, &next, &mut channel);
    path.confirm(&source, &receipt, &mut channel).unwrap();
    assert!(send(&source, &mut channel).is_none());
    let after = home.personal_get(&h).unwrap();
    assert!(after.events.is_empty());
    assert!(!PersonalAssistantView::from(&after)
        .extra
        .contains_key(INBOX));
    let shown = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
    let texts: Vec<_> = shown
        .quotes
        .iter()
        .filter_map(|row| match row {
            History::Quote { role, text, .. } if role == "human" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["yes", "next question"]);
    for (offset, expected) in [(1, "yes"), (2, "next question")] {
        let single = page(&home, &h, offset, 1, |_, _| Ok(())).unwrap();
        assert!(
            matches!(single.quotes.as_slice(), [History::Quote { text, .. }] if text == expected)
        );
    }
    assert!(quiet(&source.personal_get(&s).unwrap()));
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}
