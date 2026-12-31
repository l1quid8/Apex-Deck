use super::fixture_page as page;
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
async fn forgetting_or_correcting_a_memory_during_signing_stops_the_frame_and_its_retry() {
    for forget in [true, false] {
        let (source, dir, s) = delivery_machine(&format!("handoff-stale-{forget}"));
        let service = new_key().unwrap();
        let mut path = route(&s, "home", 2);
        path.pins.source = signing_identity(&service);
        let mut channel = Channel::fixture([5; 32], |_, _, _| Ok(()));
        let words = "Private fact before change";
        source.personal_memory_add(&s, words).unwrap();
        let id = source
            .personal_get(&s)
            .unwrap()
            .facts
            .last()
            .unwrap()
            .id
            .clone();
        let turn = path.begin(&source, &mut channel).unwrap();
        let sent = path.send(&source, turn, false, &mut channel, |doc| {
            if forget {
                source.personal_memory_forget(&s, &id)?;
            } else {
                source.personal_memory_correct(&s, &id, "New value")?;
            }
            sign(&service, doc)
        });
        assert!(sent.is_err(), "stale memory left the source");
        drop(source);
        let source = reopen(&dir);
        let archive = Archive::open(&source).unwrap();
        assert!(!serde_json::to_string(&archive).unwrap().contains(words));
        assert!(path
            .send(&source, turn, false, &mut channel, |_| panic!(
                "signed a stale copy"
            ))
            .is_err());
        assert!(quiet(&source.personal_get(&s).unwrap()));
        drop(source);
        std::fs::remove_dir_all(dir).unwrap();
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
    let mut queue = Channel::fixture([5; 32], |_, _, _| Ok(())).queued();
    let no_snapshot = |_: &serde_json::Value| panic!("Queue signed a snapshot");
    assert!(path
        .prepare_next(&source, false, &mut queue, no_snapshot)
        .is_err());
    assert!(!quiet(&source.personal_get(&s).unwrap()));
    let turn = path.begin(&source, &mut channel).unwrap();
    assert!(path
        .prepare_next(&source, false, &mut queue, no_snapshot)
        .is_err());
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
    assert!(path
        .prepare_next(&source, false, &mut queue, no_snapshot)
        .is_err());
    assert!(path
        .receive(&home, &first, &mut queue, no_snapshot)
        .is_err());
    assert!(!has_history(&home.personal_get(&h).unwrap()));
    let lost = path
        .receive(&home, &first, &mut channel, |doc| sign(&home_key, doc))
        .unwrap();
    assert!(path
        .prepare_reconcile(&source, &mut queue, no_snapshot)
        .is_err());
    assert!(path.confirm(&source, &lost, &mut queue).is_err());
    assert!(matches!(
        state(&source.personal_get(&s).unwrap()).unwrap(),
        Some(State::Sealed(_))
    ));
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
            a.events[8].received_at = a.messages.last().unwrap().at;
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

#[tokio::test]
async fn lost_commit_recovers_without_resending_or_republishing_a_forgotten_fact() {
    let (source, sdir, s) = delivery_machine("reconcile-source");
    let (home, hdir, h) = delivery_machine("reconcile-home");
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut channel = Channel::fixture([5; 32], |_, _, _| Ok(()));
    source.personal_memory_add(&s, "remove this").unwrap();
    let id = source
        .personal_get(&s)
        .unwrap()
        .facts
        .last()
        .unwrap()
        .id
        .clone();
    source.personal_memory_add(&s, "keep this").unwrap();
    let turn = path.begin(&source, &mut channel).unwrap();
    let frame = path
        .send(&source, turn, false, &mut channel, |doc| {
            sign(&service, doc)
        })
        .unwrap()
        .unwrap();
    let probe = path
        .reconcile(&source, &mut channel, |doc| sign(&service, doc))
        .unwrap();
    assert!(path
        .receive(&home, &probe, &mut channel, |_| panic!(
            "uncommitted copy acknowledged"
        ))
        .is_err());
    // Never-installed seals can exhaust their own retirement budget.
    // An installed copy must still be able to forget every one of its facts.
    home.change_assistant(&h, |a| {
        let prior = (0..=u8::MAX)
            .map(|n| memory::Reconcile {
                seal: [n; 32],
                withdrawn: BTreeSet::from([0]),
            })
            .collect::<Vec<_>>();
        a.extra.insert(
            memory::WITHDRAWALS.into(),
            serde_json::to_value(prior).unwrap(),
        );
        Ok(())
    })
    .unwrap();
    let lost = path
        .receive(&home, &frame, &mut channel, |doc| sign(&home_key, doc))
        .unwrap();
    source.personal_memory_forget(&s, &id).unwrap();
    assert!(path.confirm(&source, &lost, &mut channel).is_err());
    let old = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
    assert_eq!(old.memories.len(), 2);
    drop(source);
    let source = reopen(&sdir);
    let mut channel = Channel::fixture([6; 32], |_, _, _| Ok(()));
    let probe = path
        .reconcile(&source, &mut channel, |doc| sign(&service, doc))
        .unwrap();
    for words in ["remove this", "keep this"] {
        assert!(!std::str::from_utf8(&probe).unwrap().contains(words));
    }
    let mut altered: serde_json::Value = serde_json::from_slice(&probe).unwrap();
    altered["body"]["Check"]["withdrawn"] = serde_json::json!([]);
    assert!(path
        .receive(
            &home,
            &serde_json::to_vec(&altered).unwrap(),
            &mut channel,
            |_| panic!("signed altered withdrawal")
        )
        .is_err());
    for _ in 0..2 {
        let receipt = path
            .receive(&home, &probe, &mut channel, |doc| sign(&home_key, doc))
            .unwrap();
        path.confirm(&source, &receipt, &mut channel).unwrap();
    }
    assert!(old
        .with_current::<()>(&home, &h, || panic!("released a stale page"))
        .is_err());
    drop(home);
    let home = reopen(&hdir);
    let current = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
    assert!(
        matches!(current.memories.as_slice(), [History::Memory { text, .. }] if text == "keep this")
    );
    assert!(
        !PersonalAssistantView::from(&home.personal_get(&h).unwrap())
            .extra
            .contains_key(memory::WITHDRAWALS)
    );
    assert_eq!(
        joined_route(&source.personal_get(&s).unwrap()).unwrap(),
        path.pins
    );
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn a_restricted_removal_suppresses_retries_without_transferring_ownership() {
    for committed in [true, false] {
        let (source, sdir, s) = delivery_machine("restricted-withdrawal");
        let (home, hdir, h) = delivery_machine("restricted-receipt");
        let service = new_key().unwrap();
        let key = new_key().unwrap();
        let mut path = route(&s, &h, 2);
        path.pins.source = signing_identity(&service);
        path.pins.home = signing_identity(&key);
        let from_source = |doc: &_| sign(&service, doc);
        let from_home = |doc: &_| sign(&key, doc);
        let mut c = Channel::fixture([8; 32], |_, _, _| Ok(()));
        source.personal_memory_add(&s, "obsolete words").unwrap();
        let id = source
            .personal_get(&s)
            .unwrap()
            .facts
            .last()
            .unwrap()
            .id
            .clone();
        let original = path
            .prepare_next(&source, false, &mut c, from_source)
            .unwrap()
            .unwrap();
        if committed {
            let bytes = original
                .with_current(&source, &mut c, |b| Ok(b.to_vec()))
                .unwrap();
            path.receive(&home, &bytes, &mut c, from_home).unwrap();
        }
        source
            .change_assistant(&s, |a| {
                a.privacy.local_only = true;
                Ok(())
            })
            .unwrap();
        source.personal_memory_forget(&s, &id).unwrap();
        let removal = |source: &Host, c: &mut Channel<'_>| {
            let next = path
                .prepare_next(source, false, c, from_source)
                .unwrap()
                .unwrap();
            let bytes = next.with_current(source, c, |b| Ok(b.to_vec())).unwrap();
            assert!(!std::str::from_utf8(&bytes)
                .unwrap()
                .contains("obsolete words"));
            let ack = path.receive(&home, &bytes, c, from_home).unwrap();
            (next, ack)
        };
        // The home has processed the removal, but the receipt is delayed
        // across a privacy change. Neither COMMIT nor RETIRED may proceed.
        let (early, early_ack) = removal(&source, &mut c);
        source
            .change_assistant(&s, |a| {
                a.privacy.local_only = false;
                Ok(())
            })
            .unwrap();
        assert!(early.confirm(&path, &source, &early_ack, &mut c).is_err());
        assert!(matches!(
            state(&source.personal_get(&s).unwrap()).unwrap(),
            Some(State::Sealed(_))
        ));
        source
            .change_assistant(&s, |a| {
                a.privacy.local_only = true;
                Ok(())
            })
            .unwrap();
        let mut other = Channel::fixture([10; 32], |_, _, _| Ok(()));
        let (late, late_ack) = removal(&source, &mut other);
        let (next, ack) = removal(&source, &mut c);
        next.confirm(&path, &source, &ack, &mut c).unwrap();
        drop(source);
        let source = reopen(&sdir);
        let mut c = Channel::fixture([9; 32], |_, _, _| Ok(()));
        assert!(path
            .prepare_next(&source, false, &mut c, |_| panic!("repeated removal"))
            .is_err());
        source
            .change_assistant(&s, |a| {
                a.privacy.local_only = false;
                Ok(())
            })
            .unwrap();
        assert!(late.confirm(&path, &source, &late_ack, &mut other).is_err());
        assert!(joined_route(&source.personal_get(&s).unwrap()).is_err());
        assert!(path.begin(&source, &mut c).is_err());
        let (fresh, ack) = removal(&source, &mut c);
        fresh.confirm(&path, &source, &ack, &mut c).unwrap();
        let current = source.personal_get(&s).unwrap();
        assert!(quiet(&current));
        if committed {
            assert_eq!(joined_route(&current).unwrap(), path.pins);
        } else {
            assert!(matches!(
                state(&current).unwrap(),
                Some(State::Leaving { .. })
            ));
        }
        drop((source, home));
        std::fs::remove_dir_all(sdir).unwrap();
        std::fs::remove_dir_all(hdir).unwrap();
    }
}

#[tokio::test]
async fn next_withdraws_before_chat_then_recovers_the_pending_cursor_once() {
    let (source, sdir, s) = delivery_machine("auto-withdraw");
    let (home, hdir, h) = delivery_machine("auto-recover");
    let service = new_key().unwrap();
    let key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&key);
    let mut c = Channel::fixture([8; 32], |_, _, _| Ok(()));
    let from_source = |doc: &_| sign(&service, doc);
    let from_home = |doc: &_| sign(&key, doc);
    for word in ["old fact", "other fact"] {
        source.personal_memory_add(&s, word).unwrap();
    }
    let facts = source.personal_get(&s).unwrap().facts;
    let send = |source: &Host, c: &mut Channel<'_>| {
        let next = path
            .prepare_next(source, false, c, from_source)
            .unwrap()
            .unwrap();
        let bytes = next
            .with_current(source, c, |bytes| Ok(bytes.to_vec()))
            .unwrap();
        let ack = path.receive(&home, &bytes, c, from_home).unwrap();
        (next, bytes, ack)
    };
    let (initial, _, ack) = send(&source, &mut c);
    initial.confirm(&path, &source, &ack, &mut c).unwrap();
    source
        .personal_send(&s, "waiting", "queued question")
        .unwrap();
    // Forget while signing the queued line. Its pending cursor must survive.
    assert!(path
        .prepare_next(&source, false, &mut c, |doc| {
            source.personal_memory_forget(&s, &facts[0].id)?;
            from_source(doc)
        })
        .is_err());
    for lost in [true, false] {
        let (withdrawal, bytes, ack) = send(&source, &mut c);
        let raw = std::str::from_utf8(&bytes).unwrap();
        for text in ["old fact", "other fact", "queued question"] {
            assert!(!raw.contains(text));
        }
        if !lost {
            withdrawal.confirm(&path, &source, &ack, &mut c).unwrap();
        }
    }
    drop(source);
    let source = reopen(&sdir);
    let mut c = Channel::fixture([9; 32], |_, _, _| Ok(()));
    let (line, bytes, ack) = send(&source, &mut c);
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .contains("queued question"));
    line.confirm(&path, &source, &ack, &mut c).unwrap();
    source.personal_memory_forget(&s, &facts[1].id).unwrap();
    let (last, _, ack) = send(&source, &mut c);
    last.confirm(&path, &source, &ack, &mut c).unwrap();
    assert!(path
        .prepare_next(&source, false, &mut c, |_| panic!("repeated transfer"))
        .unwrap()
        .is_none());
    let visible = page(&home, &h, 0, 10, |_, _| Ok(())).unwrap();
    assert!(visible.memories.is_empty());
    assert_eq!(
        visible
            .quotes
            .iter()
            .filter(|row| matches!(row, History::Quote{text,..} if text == "queued question"))
            .count(),
        1
    );
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn source_rechecks_the_expiry_boundary_on_the_immutable_copy() {
    let (source, dir, id) = delivery_machine("reconcile-expiry");
    let mut a = source.personal_get(&id).unwrap();
    let mut fact = memory("short", "not permanent", 1);
    fact.expires_at = Some(42);
    a.facts.push(fact);
    let mut stored = capture(&a, &route(&id, "home", 2).pins, 1, 40)
        .unwrap()
        .references();
    stored.require_current(&a, 41).unwrap();
    assert!(stored.require_current(&a, 42).is_err());
    assert!(stored.require_current(&a, 0).is_err());
    drop(source);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn replacement_after_an_interrupted_save_fits_the_same_archive_after_restart() {
    let (source, dir, id) = delivery_machine("full-replacement");
    let path = route(&id, "home", 2);
    let turn = path.leave(&source).unwrap();
    // Simulate an interrupted save. A full-size staged copy is on disk
    // but the durable source state is still Leaving.
    let mut a = source.personal_get(&id).unwrap();
    for at in 0..256 {
        a.post("assistant", "chat", "x".repeat(16 * 1024), None, None, at);
    }
    let old = capture(&a, &path.pins, turn, now()).unwrap();
    Archive::stage(&source, &old).unwrap();
    let other = capture(
        &source.personal_get(&id).unwrap(),
        &route(&id, "other", 8).pins,
        turn,
        now(),
    )
    .unwrap();
    Archive::stage(&source, &other).unwrap();
    drop(source);
    let source = reopen(&dir);
    source
        .change_assistant(&id, |assistant| {
            assistant.messages = a.messages;
            Ok(())
        })
        .unwrap();
    let replacement = path.seal(&source, turn, false).unwrap();
    let archive = Archive::open(&source).unwrap();
    assert_ne!(old.manifest.digest, replacement.manifest.digest);
    assert!(archive.load(&old.manifest).is_err());
    archive.load(&other.manifest).unwrap();
    archive.load(&replacement.manifest).unwrap();
    drop(source);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn withdrawal_before_first_commit_blocks_late_delivery_and_allows_a_fresh_seal() {
    let (source, sdir, s) = delivery_machine("withdraw-first");
    let (home, hdir, h) = delivery_machine("withdraw-empty");
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut c = Channel::fixture([5; 32], |_, _, _| Ok(()));
    let from_source = |doc: &_| sign(&service, doc);
    let from_home = |doc: &_| sign(&home_key, doc);
    source.personal_memory_add(&s, "old").unwrap();
    let id = source
        .personal_get(&s)
        .unwrap()
        .facts
        .last()
        .unwrap()
        .id
        .clone();
    let turn = path.begin(&source, &mut c).unwrap();
    let first = path
        .prepare(&source, turn, false, &mut c, from_source)
        .unwrap()
        .unwrap();
    let late = first
        .with_current(&source, &mut c, |bytes| Ok(bytes.to_vec()))
        .unwrap();
    source
        .personal_memory_correct(&s, &id, "corrected")
        .unwrap();
    assert!(first
        .with_current::<()>(&source, &mut c, |_| panic!("sent after correction"))
        .is_err());
    let check = path
        .prepare_reconcile(&source, &mut c, from_source)
        .unwrap();
    let bytes = check
        .with_current(&source, &mut c, |bytes| Ok(bytes.to_vec()))
        .unwrap();
    let retired = path.receive(&home, &bytes, &mut c, from_home).unwrap();
    assert!(first.confirm(&path, &source, &retired, &mut c).is_err());
    check.confirm(&path, &source, &retired, &mut c).unwrap();
    let a = source.personal_get(&s).unwrap();
    assert!(quiet(&a) && !may_finish(&a) && joined_route(&a).is_err());
    drop((source, home));
    let (source, home) = (reopen(&sdir), reopen(&hdir));
    assert!(path
        .receive(&home, &late, &mut c, |_| panic!(
            "acknowledged withdrawn seal"
        ))
        .is_err());
    let next = path.begin(&source, &mut c).unwrap();
    assert_ne!(next, turn);
    let bytes = path
        .send(&source, next, false, &mut c, from_source)
        .unwrap()
        .unwrap();
    let receipt = path.receive(&home, &bytes, &mut c, from_home).unwrap();
    path.confirm(&source, &receipt, &mut c).unwrap();
    assert_eq!(Archive::open(&source).unwrap().copies.len(), 1);
    assert!(
        matches!(page(&home,&h,0,10,|_,_|Ok(())).unwrap().memories.as_slice(),
        [History::Memory{text,..}] if text=="corrected")
    );
    // Changing models or narrowing a source policy can restrict new writes.
    // Neither should keep forgotten words on a previously joined home.
    let id = source
        .personal_get(&s)
        .unwrap()
        .facts
        .last()
        .unwrap()
        .id
        .clone();
    home.change_assistant(&h, |a| {
        a.profile = Some(serde_json::from_value(serde_json::json!({
            "id":"second","display_name":"Other","backend":{"kind":"agent","tool":"gemini"},"access":"ask"
        })).unwrap());
        Ok(())
    }).unwrap();
    source
        .change_assistant(&s, |a| {
            a.privacy.allowed_endpoints = vec!["api.openai.com".into()];
            Ok(())
        })
        .unwrap();
    source.personal_memory_forget(&s, &id).unwrap();
    let probe = path
        .prepare_reconcile(&source, &mut c, from_source)
        .unwrap();
    let bytes = probe
        .with_current(&source, &mut c, |bytes| Ok(bytes.to_vec()))
        .unwrap();
    let ack = path.receive(&home, &bytes, &mut c, from_home).unwrap();
    probe.confirm(&path, &source, &ack, &mut c).unwrap();
    assert!(joined_route(&source.personal_get(&s).unwrap()).is_err());
    assert!(path.begin(&source, &mut c).is_err());
    drop(home);
    let home = reopen(&hdir);
    assert!(page(&home, &h, 0, 10, |_, _| Ok(()))
        .unwrap()
        .memories
        .is_empty());
    assert!(!serde_json::to_string(&Archive::open(&home).unwrap())
        .unwrap()
        .contains("corrected"));
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}

#[tokio::test]
async fn a_stop_during_signing_or_a_blocked_write_preserves_the_next_message() {
    let (source, sdir, s) = delivery_machine("stopped-forward");
    let (home, hdir, h) = delivery_machine("stopped-receipt");
    let service = new_key().unwrap();
    let home_key = new_key().unwrap();
    let mut path = route(&s, &h, 2);
    path.pins.source = signing_identity(&service);
    path.pins.home = signing_identity(&home_key);
    let mut c = Channel::fixture([5; 32], |_, _, _| Ok(()));
    let turn = path.begin(&source, &mut c).unwrap();
    let from_source = |doc: &_| sign(&service, doc);
    let from_home = |doc: &_| sign(&home_key, doc);
    let packet = path
        .send(&source, turn, false, &mut c, from_source)
        .unwrap()
        .unwrap();
    let first = path.receive(&home, &packet, &mut c, from_home).unwrap();
    path.confirm(&source, &first, &mut c).unwrap();
    for step in 0..3 {
        let words = format!("held line {step}");
        let event = source
            .personal_send(&s, &format!("request-{step}"), &words)
            .unwrap()
            .event_id;
        let stop = || source.personal_reply_cancel(&s, &format!("stop-{step}"), &event);
        if step == 0 {
            assert!(path
                .prepare(&source, turn, false, &mut c, |doc| {
                    stop()?;
                    from_source(doc)
                })
                .is_err());
        } else {
            let ready = path
                .prepare(&source, turn, false, &mut c, from_source)
                .unwrap()
                .unwrap();
            let bytes = ready
                .with_current(&source, &mut c, |bytes| Ok(bytes.to_vec()))
                .unwrap();
            if step == 2 {
                // Already committed. Lose the receipt before Stop.
                path.receive(&home, &bytes, &mut c, from_home).unwrap();
            }
            stop().unwrap();
            assert!(ready
                .with_current::<()>(&source, &mut c, |_| panic!("stopped frame released"))
                .is_err());
        }
        if step == 1 {
            // The source may be offline through the entire retention window.
            source
                .change_assistant(&s, |a| {
                    for _ in 0..crate::personal::MAX_SETTLED_EVENTS {
                        a.counters.event += 1;
                        let mut settled = a.events.last().unwrap().clone();
                        settled.id = format!("pe-{}", a.counters.event);
                        settled.request_id = format!("settled-{}", a.counters.event);
                        settled.source = EventSource::Pause { paused: false };
                        settled.state = EventState::Done;
                        a.events.push(settled);
                    }
                    Ok(())
                })
                .unwrap();
            source
                .personal_pause(&s, "prune-during-stop", false)
                .unwrap();
        }
        let skip = path
            .prepare(&source, turn, false, &mut c, from_source)
            .unwrap()
            .unwrap();
        let bytes = skip
            .with_current(&source, &mut c, |bytes| Ok(bytes.to_vec()))
            .unwrap();
        assert!(!std::str::from_utf8(&bytes).unwrap().contains(&words));
        assert!(skip.confirm(&path, &source, &first, &mut c).is_err());
        let ack = path.receive(&home, &bytes, &mut c, from_home).unwrap();
        skip.confirm(&path, &source, &ack, &mut c).unwrap();
    }
    source.personal_send(&s, "last", "next message").unwrap();
    let bytes = path
        .send(&source, turn, false, &mut c, from_source)
        .unwrap()
        .unwrap();
    let ack = path.receive(&home, &bytes, &mut c, from_home).unwrap();
    path.confirm(&source, &ack, &mut c).unwrap();
    let shown = page(&home, &h, 0, 20, |_, _| Ok(())).unwrap();
    let messages = shown
        .quotes
        .iter()
        .filter_map(|r| match r {
            History::Quote { role, text, .. } if role == "human" => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(messages, ["held line 2", "next message"]);
    drop((source, home));
    std::fs::remove_dir_all(sdir).unwrap();
    std::fs::remove_dir_all(hdir).unwrap();
}
