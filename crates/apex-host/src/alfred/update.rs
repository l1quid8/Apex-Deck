//! Moving between versions of Deck without losing what the user set up:
//! the first run after an update, and a return from an older version.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::home::Card;
use crate::personal::{PersonalAssistant, PersonalDocument, ScheduleStatus};
use crate::personal_responsibilities::PlainWatch;

/// An older Deck rewrites schedules, messages and watches from its own types and
/// drops what it doesn't know, but it keeps unknown fields of the whole document.
const KEY: &str = "alfredKept";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Kept {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    paused: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    cards: BTreeMap<String, Card>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    watches: BTreeMap<String, PlainWatch>,
}

impl Kept {
    fn of(assistant: &PersonalAssistant) -> Option<Self> {
        let kept = Self {
            paused: assistant.schedules.iter().filter(|s| s.paused).map(|s| s.id.clone()).collect(),
            cards: assistant.messages.iter().filter_map(|m| Some((m.id.clone(), m.card.clone()?))).collect(),
            watches: assistant.responsibilities.iter().filter_map(|w| Some((w.id.clone(), w.plain.clone()?))).collect(),
        };
        (!kept.paused.is_empty() || !kept.cards.is_empty() || !kept.watches.is_empty()).then_some(kept)
    }

    /// Only what is missing comes back. Something the user changed or ended in
    /// the older version stays that way.
    fn give_back(mut self, assistant: &mut PersonalAssistant) {
        for schedule in assistant.schedules.iter_mut().filter(|s| s.status == ScheduleStatus::Proposed && s.next_at.is_none()) {
            schedule.paused |= self.paused.contains(&schedule.id);
        }
        for message in assistant.messages.iter_mut().filter(|m| m.card.is_none() && m.legacy.is_none()) {
            message.card = self.cards.remove(&message.id);
        }
        for watch in assistant.responsibilities.iter_mut().filter(|w| w.plain.is_none()) {
            watch.plain = self.watches.remove(&watch.id);
        }
    }
}

/// The copy to save beside the assistants, if there is anything an older Deck would drop.
pub(crate) fn with_kept(document: &PersonalDocument) -> Option<PersonalDocument> {
    let kept: BTreeMap<&str, Kept> = document.assistants.iter().filter_map(|a| Some((a.id.as_str(), Kept::of(a)?))).collect();
    if kept.is_empty() { return None; }
    let mut document = document.clone();
    let kept = serde_json::to_value(&kept).ok()?;
    document.extra.insert(KEY.into(), kept);
    Some(document)
}

/// Put back what an older Deck dropped since the last save here.
pub(crate) fn give_back(document: &mut PersonalDocument) {
    let Some(kept) = document.extra.remove(KEY) else { return };
    let Ok(mut kept) = serde_json::from_value::<BTreeMap<String, Kept>>(kept) else { return };
    for assistant in &mut document.assistants {
        if let Some(kept) = kept.remove(&assistant.id) { kept.give_back(assistant); }
    }
}

impl crate::Host {
    /// Keep the assistant's projects current. The first time after an update, also
    /// fold its older permission settings into the one policy. What the user's Full
    /// access already covered (schedules, waiting tasks, queued handoffs) stays
    /// covered; anything on the Always ask list is still held when it runs.
    pub(crate) fn adopt_alfred(&self, assistant: &mut PersonalAssistant, at: u64) {
        if assistant.policy.is_some() { return self.keep_alfred_projects(assistant); }
        let before = assistant.clone();
        super::policy::migrate(assistant, at);
        self.keep_alfred_projects(assistant);
        crate::personal_worker::carry_full_access(&before, assistant);
        if let Err(why) = self.carry_standing_handoffs(&before, assistant) {
            eprintln!("Personal assistant handoffs after an update: {why}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> PersonalDocument {
        serde_json::from_value(json!({"version":1,"assistants":[{
            "id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":["/w"],"paused":false,
            "revision":1,"createdAt":0,"counters":{"message":2,"event":0,"task":0,"decision":0},
            "messages":[
                {"id":"pm-1","role":"assistant","kind":"chat","text":"Lock it in?","at":1,
                 "card":{"kind":"proposal","proposal":{"change":{"kind":"rule","ask":"commands"},"words":"ask before commands"}}},
                {"id":"pm-2","role":"human","kind":"chat","text":"Hi","at":2}
            ],
            "events":[],"tasks":[],
            "schedules":[
                {"id":"s-1","goal":"Build","argv":["make"],"dailyAt":"08:00","status":"proposed","paused":true,"createdAt":1,"paramsHash":"h"},
                {"id":"s-2","goal":"Test","argv":["make","test"],"dailyAt":"09:00","status":"proposed","createdAt":1,"paramsHash":"h"}
            ]
        }],"legacyDocumentMetadata":{"keep":true}})).unwrap()
    }

    /// What an older Deck writes back: its own fields, and unknown ones at the top.
    fn through_an_older_deck(saved: &PersonalDocument) -> PersonalDocument {
        let mut value = serde_json::to_value(saved).unwrap();
        for schedule in value["assistants"][0]["schedules"].as_array_mut().unwrap() { schedule.as_object_mut().unwrap().remove("paused"); }
        for message in value["assistants"][0]["messages"].as_array_mut().unwrap() { message.as_object_mut().unwrap().remove("card"); }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_trip_through_an_older_deck_keeps_paused_schedules_and_unanswered_cards() {
        let original = document();
        let saved = with_kept(&original).unwrap();
        let mut back = through_an_older_deck(&saved);
        assert!(!back.assistants[0].schedules[0].paused && back.assistants[0].messages[0].card.is_none());
        give_back(&mut back);
        assert_eq!(back, original, "nothing else changes, and the copy itself is gone");
    }

    #[test]
    fn a_schedule_started_in_the_older_deck_is_not_paused_again() {
        let mut back = through_an_older_deck(&with_kept(&document()).unwrap());
        back.assistants[0].schedules[0].status = ScheduleStatus::Active;
        give_back(&mut back);
        assert!(!back.assistants[0].schedules[0].paused);
    }

    #[test]
    fn a_document_with_nothing_to_keep_is_saved_as_it_is() {
        let mut plain = document();
        plain.assistants[0].schedules.clear();
        plain.assistants[0].messages.clear();
        assert!(with_kept(&plain).is_none());
    }
}
