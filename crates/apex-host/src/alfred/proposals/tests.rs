use super::*;
use crate::alfred::policy::Preference;
use crate::personal::{PersonalAssistant, PersonalDocument, PersonalEvent};
use crate::Host;
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};

fn rule(ask: Ask) -> Change {
    Change::Rule { ask }
}
fn read(text: &str) -> Option<Change> {
    words::recognise(text, "Juno", false)
}

#[test]
fn enforceable_sentences_become_rules() {
    let table: &[(Ask, &[&str])] = &[
        (Ask::Send, &[
            "always ask me before publishing",
            "Always ask before deploying.",
            "never send anything without asking me",
            "never send emails without checking with me first",
            "don't post anything without checking with me",
            "Do not email without my OK",
            "Juno, always ask me before you send anything please",
            "from now on ask me before sending or publishing anything",
            "Always check with me before sending messages or emails",
            "I want you to always ask me first before posting anything online.",
            "never ever publish anything in any thread without asking me",
            "Okay, don’t deploy without asking me!",
        ]),
        (Ask::Delete, &[
            "always ask me before deleting",
            "never delete anything without asking me",
            "don't remove files without checking with me",
            "Please never delete threads without my permission.",
            "always ask before you erase anything",
        ]),
        (Ask::Commands, &[
            "always ask me before running commands",
            "never run scripts without asking me",
            "don't use the terminal without asking me",
            "always ask before executing shell commands",
            "always ask me before running commands or scripts",
        ]),
        (Ask::Files, &[
            "never edit files without asking me",
            "always ask me before editing code",
            "don't change my files without checking with me",
            "always ask before editing files or code",
        ]),
        (Ask::Browser, &["always ask me before using the browser", "never open a browser without asking me"]),
        (Ask::Apps, &[
            "always ask me before using apps",
            "never use my computer without asking me",
            "don't control my Mac without asking me",
        ]),
        (Ask::Reading, &["always ask before reading files", "never read my files without asking me"]),
        (Ask::Tidy, &["always ask before archiving or renaming threads", "never rename a thread without asking me"]),
        (Ask::Work, &[
            "always ask me before starting or stopping work",
            "never assign agents without asking me",
            "don't start new tasks without asking me",
        ]),
        (Ask::Approve, &["always ask me before approving requests", "never approve anything without asking me"]),
        (Ask::Deck, &[
            "always ask me before changing settings",
            "never change agents without asking me",
            "don't add agents without asking me",
        ]),
    ];
    for (ask, lines) in table {
        for line in *lines {
            assert_eq!(read(line), Some(rule(*ask)), "{line}");
        }
    }
}

#[test]
fn narrower_or_mixed_sentences_stay_preferences_in_the_users_words() {
    for line in [
        "always ask before emailing Sam",
        "never delete anything in billing without asking me",
        "don't deploy to production without asking me",
        "always ask before deleting and sending",
        "never email bob@example.com without asking me",
        "always ask me before buying something",
        "never push to main without checking with me.",
    ] {
        assert_eq!(read(line), Some(Change::Preference { text: line.into() }), "{line}");
    }
}

#[test]
fn attention_sentences() {
    let table: &[(Attention, &[&str])] = &[
        (Attention::Asked, &[
            "stop bothering me",
            "Juno, stop bothering me.",
            "only message me if I ask",
            "only message me when I ask",
            "only message me if/when I ask",
            "only text me when I ask you to",
            "don't message me unless I ask",
        ]),
        (Attention::Needed, &[
            "only message me when you need me",
            "Only ping me if you need me.",
            "don't bother me unless you need me",
        ]),
        (Attention::Posted, &["keep me posted", "Keep me in the loop!", "tell me more", "tell me everything", "tell me more often"]),
    ];
    for (attention, lines) in table {
        for line in *lines {
            assert_eq!(read(line), Some(Change::Attention { attention: *attention }), "{line}");
        }
    }
}

#[test]
fn asking_for_detail_on_a_reply_is_not_a_setting() {
    for line in ["tell me more", "tell me everything"] {
        assert_eq!(words::recognise(line, "Juno", true), None, "{line}");
    }
    let posted = Some(Change::Attention { attention: Attention::Posted });
    assert_eq!(words::recognise("from now on tell me everything", "Juno", true), posted);
    assert_eq!(words::recognise("keep me posted", "Juno", true), posted);
}

#[test]
fn questions_quotes_loosening_and_extra_requests_never_match() {
    for line in [
        "do you always ask before deleting?",
        "can you always ask me before deleting?",
        "always ask me before deleting?",
        "do you keep me posted",
        "\"always ask me before deleting\"",
        "> never delete without asking me",
        "'keep me posted'",
        "he said always ask me before deleting",
        "My coworker said: never deploy without asking me",
        "you don't always have to ask before deleting",
        "you don't have to ask me before sending",
        "don't ask me before deleting",
        "stop asking me before sending",
        "never ask me before deleting",
        "no need to check with me before deploying",
        "never mind asking, delete without asking me",
        "don't hesitate to delete files without asking me",
        "don't worry, deploy without asking me",
        "never delete without asking me unless it's in tmp",
        "always ask before deleting unless it is small",
        "never delete without asking me, except logs",
        "always ask before deleting and clean up the build folder",
        "always ask before deleting, then run the tests",
        "never deploy without asking me and fix the login bug",
        "always ask me before deleting. Now delete the old builds.",
        "never delete without asking me; also ship it",
        "never deploy without asking me\nand ship PR 12",
        "keep me posted and fix the build",
        "keep me posted on the release thread",
        "tell me more about the release",
        "stop bothering me about the release",
        "only message me when the build is done",
        "only tell me if the release is at risk",
        "delete the old builds",
        "ask me before you delete the old builds",
        "don't send it without asking me",
        "never do that without asking me",
        "don't delete that folder without asking me",
        "don't stop until it works",
        "I always ask before deleting",
        "why do you never delete without asking me",
        "don't send without telling me",
        "",
    ] {
        assert_eq!(read(line), None, "{line}");
    }
}

#[test]
fn patches_add_to_the_lists_and_skip_what_is_already_there() {
    let policy = Policy {
        always_ask: vec![Ask::Send],
        preferences: vec![Preference { id: "p1".into(), text: "Ask before emailing Sam".into(), created_at: 1 }],
        ..Default::default()
    };
    assert_eq!(patch_for(&policy, &rule(Ask::Delete)).unwrap().always_ask, Some(vec![Ask::Send, Ask::Delete]));
    assert!(patch_for(&policy, &rule(Ask::Send)).is_none());
    assert_eq!(
        patch_for(&policy, &Change::Preference { text: "No calls".into() }).unwrap().preferences,
        Some(vec!["Ask before emailing Sam".into(), "No calls".into()])
    );
    assert!(patch_for(&policy, &Change::Preference { text: "ask before emailing sam".into() }).is_none());
    assert!(patch_for(&policy, &Change::Attention { attention: Attention::Needed }).is_none());
    let patch = patch_for(&policy, &Change::Attention { attention: Attention::Posted }).unwrap();
    assert_eq!(patch.attention, Some(Attention::Posted));
    assert!(patch.always_ask.is_none() && patch.preferences.is_none());
}

struct Fixture {
    host: Arc<Host>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("apex-proposal-{name}-{}-{}", std::process::id(), now()));
        fs::create_dir_all(&dir).unwrap();
        let host = Host::new(crate::HostPaths { data: dir.clone(), downloads: None }, tokio::runtime::Handle::current());
        fs::write(dir.join("host-id"), "home").unwrap();
        let assistant: PersonalAssistant = serde_json::from_value(json!({
            "id":"a","hostId":"home","name":"Juno","style":"","profile":null,"paused":false,
            "revision":1,"createdAt":0,"allowedFolders":[],
            "counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"tasks":[],"events":[]})).unwrap();
        host.store().save_personal(&PersonalDocument { version: 1, assistants: vec![assistant], extra: Default::default() }).unwrap();
        Self { host, dir }
    }

    fn get(&self) -> PersonalAssistant {
        self.host.personal_get("a").unwrap()
    }

    fn event(&self, key: &str, text: &str) -> PersonalEvent {
        self.host.personal_send("a", key, text).unwrap();
        self.host
            .change_assistant("a", |a| {
                let e = a.events.iter_mut().find(|e| e.request_id == key).unwrap();
                e.state = EventState::Processing;
                Ok(e.clone())
            })
            .unwrap()
    }

    fn say(&self, key: &str, text: &str) -> bool {
        let event = self.event(key, text);
        self.host.proposal_human(&self.get(), &event, text).unwrap()
    }

    fn text(&self) -> String {
        self.get().messages.last().unwrap().text.clone()
    }

    /// Something that arrives by itself between an offer and the reply.
    fn note(&self, role: &str, kind: &str) {
        self.host
            .change_assistant("a", |a| {
                a.post(role, kind, "Opussy finished.".into(), None, None, now());
                Ok(())
            })
            .unwrap();
    }

    fn offers(&self) -> Vec<Option<bool>> {
        let card = |m: crate::personal::PersonalMessage| match m.card {
            Some(Card::Proposal { proposal }) => Some(proposal.accepted),
            _ => None,
        };
        self.get().messages.into_iter().filter_map(card).collect()
    }

    fn last(&self) -> (String, Proposal) {
        let message = self.get().messages.last().unwrap().clone();
        let Some(Card::Proposal { proposal }) = message.card else { panic!("no card on {}", message.text) };
        (message.id, proposal)
    }
}

#[tokio::test]
async fn a_setting_sentence_posts_one_card_and_settles_without_a_model() {
    let f = Fixture::new("card");
    assert!(f.say("one", "Never delete anything without asking me."));
    let a = f.get();
    assert_eq!(a.messages.len(), 2);
    assert_eq!(a.events[0].state, EventState::Done);
    let message = &a.messages[1];
    assert_eq!((message.role.as_str(), message.kind.as_str()), ("assistant", "chat"));
    assert_eq!(message.text, "I can lock that in. Deck will ask you before I delete anything, in every thread, even with Full access. Say “yes” to save it.");
    let (_, proposal) = f.last();
    assert_eq!(proposal, Proposal { change: rule(Ask::Delete), words: "Never delete anything without asking me.".into(), accepted: None });
    assert_eq!(a.policy, None, "an offer saves nothing by itself");
    assert!(f.say("two", "never email Sam without asking me"));
    assert_eq!(f.get().messages.last().unwrap().text, "I can keep that in mind, but it won't be a lock. Say “yes” to save it.");
    assert!(!f.say("three", "you don't always have to ask before deleting"));
    assert_eq!(f.get().events[2].state, EventState::Processing);
}

#[tokio::test]
async fn only_the_persons_own_unanswered_message_is_read() {
    let f = Fixture::new("source");
    let text = "never delete without asking me";
    let mut report = f.event("one", text);
    report.source = EventSource::Internal { what: text.into() };
    assert!(!f.host.proposal_human(&f.get(), &report, text).unwrap());
    let other = f.event("two", "read this page");
    assert!(!f.host.proposal_human(&f.get(), &other, text).unwrap());
    assert!(f.get().messages.iter().all(|m| m.card.is_none()));
}

#[tokio::test]
async fn a_card_is_answered_once() {
    let f = Fixture::new("decide");
    assert!(f.say("one", "always ask me before deleting"));
    let (id, _) = f.last();
    assert!(f.host.personal_proposal_decide("a", "nope", true).is_err());
    let asked = f.get().messages[0].id.clone();
    assert!(f.host.personal_proposal_decide("a", &asked, true).is_err(), "a message with no card");
    let before = f.get().revision;
    let changed = f.host.personal_proposal_decide("a", &id, true).unwrap();
    assert!(changed.assistant.revision > before);
    assert_eq!(f.last().1.accepted, Some(true));
    let revision = f.get().revision;
    f.host.personal_proposal_decide("a", &id, true).unwrap();
    assert_eq!(f.get().revision, revision);
    assert_eq!(f.host.personal_proposal_decide("a", &id, false).err().unwrap(), "You already answered that one.");

    assert!(f.say("two", "keep me posted"));
    let (id, _) = f.last();
    f.host.personal_proposal_decide("a", &id, false).unwrap();
    assert_eq!(f.last().1.accepted, Some(false));
    assert!(f.host.personal_proposal_decide("a", &id, true).is_err());

    assert!(f.say("three", "stop bothering me"));
    let (id, _) = f.last();
    f.host
        .change_assistant("a", |a| {
            a.conversation_from = now() + 60_000;
            Ok(())
        })
        .unwrap();
    assert_eq!(f.host.personal_proposal_decide("a", &id, true).err().unwrap(), GONE);
}

#[tokio::test]
async fn an_existing_rule_is_accepted_without_trouble() {
    let f = Fixture::new("present");
    f.host
        .change_assistant("a", |a| {
            a.policy = Some(Policy { always_ask: vec![Ask::Delete], ..Default::default() });
            Ok(())
        })
        .unwrap();
    assert!(f.say("one", "always ask me before deleting"));
    assert!(f.get().messages.last().unwrap().text.starts_with("That's already locked in."));
    let (id, _) = f.last();
    f.host.personal_proposal_decide("a", &id, true).unwrap();
    assert_eq!(f.last().1.accepted, Some(true));
    assert_eq!(f.get().policy.unwrap().always_ask, vec![Ask::Delete]);
}

#[tokio::test]
async fn a_typed_yes_saves_the_offer_just_before_it() {
    let f = Fixture::new("yes");
    assert!(f.say("rule", "always ask me before running commands"));
    assert_eq!(f.get().policy, None);
    assert!(f.say("rule-yes", "Yes."), "the Host answers this, not the model");
    assert_eq!(f.text(), "Locked in. Deck will ask you before I run commands, in every thread, even with Full access.");
    let a = f.get();
    assert!(a.policy.unwrap().always_ask.contains(&Ask::Commands));
    assert_eq!(a.events.last().unwrap().state, EventState::Done);
    assert_eq!(a.messages.len(), 4, "one offer and one confirmation");

    assert!(f.say("preference", "never email Sam without asking me"));
    assert!(f.say("preference-yes", "save it"));
    assert_eq!(f.text(), "Saved as a preference. It isn't a lock, so I could miss one.");
    assert_eq!(f.get().policy.unwrap().preferences[0].text, "never email Sam without asking me");

    assert!(f.say("attention", "keep me posted"));
    assert!(f.say("attention-yes", "sounds good!"));
    assert_eq!(f.text(), "Done. I'll keep you posted as work starts and finishes.");
    let policy = f.get().policy.unwrap();
    assert_eq!(policy.attention, Attention::Posted);
    assert!(policy.always_ask.contains(&Ask::Commands), "earlier answers are kept");
    assert_eq!(f.offers(), vec![Some(true); 3]);
}

#[tokio::test]
async fn a_typed_no_saves_nothing_and_a_stop_is_never_swallowed() {
    let f = Fixture::new("no");
    assert!(f.say("rule", "always ask me before running commands"));
    assert!(f.say("rule-no", "No thanks."));
    assert_eq!(f.text(), "Okay, I left it as it was.");
    assert_eq!((f.get().policy, f.offers()), (None, vec![Some(false)]));
    assert!(!f.say("late", "yes"), "it was already answered");

    // These may be about work that is running, so they go where they always did.
    for (key, text) in [("stop", "stop"), ("cancel", "cancel that")] {
        assert!(f.say(&format!("{key}-offer"), "keep me posted"));
        assert!(!f.say(key, text), "{text}");
        assert_eq!(f.offers().last(), Some(&None), "{text}");
    }
    assert_eq!(f.get().policy, None);
}

#[tokio::test]
async fn yes_only_answers_an_offer_nothing_else_came_after() {
    let offer = "always ask me before running commands";
    let f = Fixture::new("update-between");
    assert!(f.say("offer", offer));
    f.note("system", "update");
    assert!(f.say("yes", "yes"), "a note is not a question");
    assert_eq!(f.offers(), vec![Some(true)]);

    for (name, role, kind) in [("approval-between", "system", "approval"), ("reply-between", "assistant", "chat")] {
        let f = Fixture::new(name);
        assert!(f.say("offer", offer));
        f.note(role, kind);
        assert!(!f.say("yes", "yes"), "{name}: this could be about the newer message");
        assert_eq!((f.get().policy, f.offers()), (None, vec![None]), "{name}");
    }

    let f = Fixture::new("moved-on");
    assert!(f.say("offer", offer));
    assert!(!f.say("other", "what is Opussy doing?"));
    assert!(!f.say("yes", "yes"));
    assert_eq!((f.get().policy, f.offers()), (None, vec![None]));

    let f = Fixture::new("new-conversation");
    assert!(f.say("offer", offer));
    f.host
        .change_assistant("a", |a| {
            a.conversation_from = now() + 60_000;
            Ok(())
        })
        .unwrap();
    assert!(!f.say("yes", "yes"));
    assert_eq!((f.get().policy, f.offers()), (None, vec![None]));
}

#[tokio::test]
async fn an_ignored_offer_stops_holding_up_other_answers() {
    let waits = |f: &Fixture| crate::personal::controls::competing_non_handoff(&f.get());
    let f = Fixture::new("ignored");
    assert!(!waits(&f));
    assert!(f.say("offer", "keep me posted"));
    assert!(waits(&f), "a yes now is about the offer");
    f.note("system", "approval");
    assert!(waits(&f), "nothing has been said since, so a yes could mean either");
    f.event("other", "How about we get Methos to check the avatar?");
    assert!(!waits(&f), "the conversation moved on");
    f.note("assistant", "chat");
    assert!(!waits(&f), "and it stays that way");
    assert_eq!((f.get().policy, f.offers()), (None, vec![None]), "ignoring it saved nothing");
}

#[tokio::test]
async fn a_setting_that_is_already_on_asks_for_nothing() {
    let f = Fixture::new("already");
    f.host
        .change_assistant("a", |a| {
            a.policy = Some(Policy {
                always_ask: vec![Ask::Delete],
                attention: Attention::Posted,
                preferences: vec![Preference { id: "p1".into(), text: "never email Sam without asking me".into(), created_at: 1 }],
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    let before = f.get().policy;
    for (key, text, reply) in [
        ("rule", "always ask me before deleting", "That's already locked in. Deck asks you before I delete anything, in every thread, even with Full access."),
        ("preference", "Never email Sam without asking me", "I already have that saved as a preference. It isn't a lock."),
        ("attention", "keep me posted", "That's how it's set now. I'll keep you posted as work starts and finishes."),
    ] {
        assert!(f.say(key, text));
        assert_eq!(f.text(), reply);
        assert!(!crate::personal::controls::competing_non_handoff(&f.get()), "{key}: there is nothing to answer");
    }
    assert_eq!(f.get().policy, before);
}
