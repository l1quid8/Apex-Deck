//! Temporary copies of an agent ("Thadious 2"), so one agent can take
//! several jobs at once. A copy is an ordinary roster entry with its own id,
//! so its slot, folder, branch, steps and provider conversation are its own.
//! The room records which original it came from; this module decides its
//! id, name and number and enforces the per-agent limit.
use crate::{mention_for, ParticipantConfig, ParticipantId, Room};

/// The most copies a machine can be set to allow one agent in one thread.
pub const MAX_COPIES_PER_AGENT: usize = 20;
/// The per-agent limit on a machine whose setting was never changed.
pub const DEFAULT_COPIES_PER_AGENT: usize = 4;

/// The roster entry for a new copy of `original`, numbered `number` or the
/// next free number. The settings are frozen from the original as they are now.
pub fn plan_copy(room: &Room, original: &ParticipantId, number: Option<usize>) -> Result<ParticipantConfig, String> {
    plan_copy_limited(room, original, number, MAX_COPIES_PER_AGENT)
}

/// `plan_copy` with the machine's own per-agent limit (Settings, 1 to 20).
pub fn plan_copy_limited(room: &Room, original: &ParticipantId, number: Option<usize>, max_per_agent: usize) -> Result<ParticipantConfig, String> {
    let max = max_per_agent.clamp(1, MAX_COPIES_PER_AGENT);
    if !room.kind().is_work() {
        return Err("Agent copies work only in work threads.".into());
    }
    if room.is_agent_copy(original) {
        return Err("A copy can't have copies of its own.".into());
    }
    let configs = room.configs();
    let base = configs.iter().find(|c| &c.id == original).ok_or("Unknown participant in this thread.")?;
    let existing = room.agent_copies().values().filter(|o| *o == original).count();
    if existing >= max {
        let copies = if max == 1 { "copy" } else { "copies" };
        return Err(format!("{} already has {max} {copies} in this thread.", base.display_name));
    }
    let taken = |n: usize| {
        let name = format!("{} {n}", base.display_name);
        let probe = ParticipantConfig { display_name: name, ..base.clone() };
        let mention = mention_for(&probe);
        configs.iter().any(|c| mention_for(c) == mention)
    };
    let n = match number {
        Some(n) => {
            let next = next_free(&taken);
            if n != next {
                return Err(format!("The next copy of {} is @{}-{next}.", base.display_name, mention_for(base)));
            }
            n
        }
        None => next_free(&taken),
    };
    let mut config = base.clone();
    config.id = ParticipantId::new(format!("{}-copy{n}-{}", original.as_str(), suffix()));
    config.display_name = format!("{} {n}", base.display_name);
    Ok(config)
}

fn next_free(taken: &dyn Fn(usize) -> bool) -> usize {
    (2..).find(|n| !taken(*n)).unwrap()
}

/// A random tail, so a later copy with a reused number starts with a fresh
/// folder and provider conversation instead of an old copy's.
fn suffix() -> String {
    let mut bytes = [0u8; 3];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        bytes = [(nanos >> 16) as u8, (nanos >> 8) as u8, nanos as u8];
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The original and copy number for a mention like `thadious-2` that no one
/// in the room answers to yet: the person is asking for a new copy.
pub fn requested_copy(room: &Room, word: &str) -> Option<(ParticipantId, usize)> {
    let configs = room.configs();
    if configs.iter().any(|c| mention_for(c) == word) {
        return None;
    }
    let (stem, number) = word.rsplit_once('-')?;
    // Canonical digits only: `@thadious-02` would start "Thadious 2", which
    // the message itself then fails to address.
    let number: usize = number.parse().ok().filter(|n: &usize| *n >= 2 && n.to_string() == number)?;
    let original = configs.iter().find(|c| mention_for(c) == stem && !room.is_agent_copy(&c.id))?;
    Some((original.id.clone(), number))
}

/// The originals whose new copies `text` asks for, in mention order, each once.
pub fn requested_originals(room: &Room, text: &str) -> Vec<ParticipantId> {
    if !room.kind().is_work() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for word in crate::mentioned_words(text) {
        if let Some((original, _)) = requested_copy(room, &word) {
            if !found.contains(&original) { found.push(original); }
        }
    }
    found
}

/// Who a person's message goes to, before the copies it asks for exist.
/// `@thadious-2` while only Thadious is here counts as naming Thadious's
/// lane: the message never falls back to whoever was tagged last. Clients
/// queue and show the message under these ids; the host then starts the copy
/// and the copy answers.
pub fn preview_targets(room: &Room, text: &str) -> Vec<ParticipantId> {
    let originals = requested_originals(room, text);
    if originals.is_empty() {
        return room.resolve_targets(text);
    }
    let mut targets = match crate::parse_mentions(text, &room.configs()) {
        crate::MentionTarget::None => Vec::new(),
        _ => room.resolve_targets(text),
    };
    for original in originals {
        if !targets.contains(&original) { targets.push(original); }
    }
    targets
}

/// The original a copy's id names (`thadious-copy2-a1b2c3` → `thadious`).
/// The room forgets a copy once it leaves, but its commits and reviews
/// outlive it; this keeps an agent and its copies one family for review.
pub fn original_in_copy_id(id: &str) -> Option<&str> {
    let (rest, tail) = id.rsplit_once('-')?;
    let (original, number) = rest.rsplit_once("-copy")?;
    let tail_ok = tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    let number_ok = number.parse::<usize>().is_ok_and(|n| n >= 2 && n.to_string() == number);
    (tail_ok && number_ok && !original.is_empty()).then_some(original)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ScriptedParticipant;
    use std::sync::Arc;

    fn room(names: &[&str]) -> Room {
        let roster = names.iter().map(|n| Arc::new(ScriptedParticipant::new(n, &[])) as Arc<dyn crate::Participant>).collect();
        Room::new(roster, Default::default())
    }

    fn add(room: &mut Room, config: ParticipantConfig, original: &str) {
        assert!(room.add_agent_copy(Arc::new(ScriptedParticipant::from_config(config)), &ParticipantId::new(original)));
    }

    #[test]
    fn numbers_from_two_and_freezes_settings() {
        let mut r = room(&["thadious", "forge"]);
        let first = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        assert_eq!(mention_for(&first), "thadious-2");
        assert!(first.id.as_str().starts_with("thadious-copy2-"));
        add(&mut r, first.clone(), "thadious");
        let second = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        assert_eq!(mention_for(&second), "thadious-3");
        assert_eq!(r.copy_of(&first.id), Some(&ParticipantId::new("thadious")));
    }

    #[test]
    fn skips_a_person_made_agent_with_the_same_name() {
        let mut r = room(&["thadious"]);
        let mut clash = r.configs()[0].clone();
        clash.id = ParticipantId::new("mine");
        clash.display_name = "Thadious 2".into();
        assert!(r.add_participant(Arc::new(ScriptedParticipant::from_config(clash))));
        let copy = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        assert_eq!(mention_for(&copy), "thadious-3");
        assert_eq!(requested_copy(&r, "thadious-2"), None, "a real agent answers to it");
        assert_eq!(requested_copy(&r, "thadious-3"), Some((ParticipantId::new("thadious"), 3)));
    }

    #[test]
    fn a_new_copy_mention_names_its_originals_lane_not_the_fallback() {
        let r = room(&["negron", "opussy"]);
        let ids = |v: &[&str]| v.iter().map(|s| ParticipantId::new(*s)).collect::<Vec<_>>();
        assert_eq!(preview_targets(&r, "@negron-2 sleep 45"), ids(&["negron"]));
        assert_eq!(preview_targets(&r, "@opussy and @negron-2 look"), ids(&["opussy", "negron"]));
        assert_eq!(preview_targets(&r, "no tag"), r.resolve_targets("no tag"));
        assert_eq!(preview_targets(&r, "@negron-02 hi"), r.resolve_targets("@negron-02 hi"), "not a copy request");
        assert_eq!(requested_originals(&r, "@negron-2 @negron-3 @opussy-2"), ids(&["negron", "opussy"]));
    }

    #[test]
    fn copy_mentions_preview_nothing_special_outside_work_threads() {
        let r = room(&["negron", "opussy"]).with_kind(crate::RoomKind::Chat);
        assert!(requested_originals(&r, "@negron-2 hi").is_empty());
        assert_eq!(preview_targets(&r, "@negron-2 hi"), r.resolve_targets("@negron-2 hi"));
    }

    #[test]
    fn caps_copies_and_refuses_copies_of_copies() {
        let mut r = room(&["thadious"]);
        let mut first = None;
        for _ in 0..MAX_COPIES_PER_AGENT {
            let c = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
            first.get_or_insert(c.id.clone());
            add(&mut r, c, "thadious");
        }
        let err = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap_err();
        assert!(err.contains("already has 20 copies"), "{err}");
        // Two-digit numbers are their own handles, not "-2" with more on the end.
        let names: Vec<String> = r.configs().iter().map(mention_for).collect();
        assert_eq!(names.last().map(String::as_str), Some("thadious-21"));
        let second = r.configs().iter().find(|c| mention_for(c) == "thadious-2").unwrap().id.clone();
        assert_eq!(r.resolve_targets("@thadious-2 look"), vec![second]);
        assert!(plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 99).is_err(), "an out-of-range limit is clamped to 20");
        assert!(plan_copy(&r, &first.unwrap(), None).unwrap_err().contains("can't have copies"));
    }

    #[test]
    fn the_machine_limit_caps_copies_below_the_maximum() {
        let mut r = room(&["thadious"]);
        let c = plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 1).unwrap();
        add(&mut r, c, "thadious");
        let err = plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 1).unwrap_err();
        assert!(err.contains("already has 1 copy in"), "{err}");
        assert!(plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 2).is_ok());
        // Out-of-range limits are clamped, never zero or above the maximum.
        assert!(plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 0).is_err());
        assert!(plan_copy_limited(&r, &ParticipantId::new("thadious"), None, 99).is_ok());
    }

    #[test]
    fn a_number_ahead_of_the_next_is_refused() {
        let r = room(&["thadious"]);
        let err = plan_copy(&r, &ParticipantId::new("thadious"), Some(4)).unwrap_err();
        assert!(err.contains("@thadious-2"), "{err}");
        assert!(plan_copy(&r, &ParticipantId::new("thadious"), Some(2)).is_ok());
        assert_eq!(requested_copy(&r, "thadious-1"), None);
        assert_eq!(requested_copy(&r, "forge-2"), None);
        assert_eq!(requested_copy(&r, "thadious-02"), None, "leading zero");
        assert_eq!(requested_copy(&r, "thadious-+2"), None, "sign");
    }

    #[test]
    fn a_fork_leaves_copies_behind() {
        let mut r = room(&["thadious"]);
        let copy = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        add(&mut r, copy.clone(), "thadious");
        let fork = r.snapshot().fork(0);
        assert!(fork.agent_copies.is_empty());
        assert!(fork.participants.iter().all(|p| p.id != copy.id));
        assert!(fork.participants.iter().any(|p| p.id.as_str() == "thadious"));
    }

    #[test]
    fn a_copy_id_names_its_original() {
        let r = room(&["thadious"]);
        let copy = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        assert_eq!(original_in_copy_id(copy.id.as_str()), Some("thadious"));
        assert_eq!(original_in_copy_id("my-agent-copy3-0a9f3c"), Some("my-agent"));
        for not_copy in ["thadious", "thadious-2", "thadious-copy2-zzzzzz", "thadious-copy1-a1b2c3", "thadious-copy02-a1b2c3", "-copy2-a1b2c3", "thadious-copy2-a1b2c"] {
            assert_eq!(original_in_copy_id(not_copy), None, "{not_copy}");
        }
    }

    #[test]
    fn copies_never_answer_all_or_untagged_and_survive_a_snapshot() {
        let mut r = room(&["thadious"]);
        let c = plan_copy(&r, &ParticipantId::new("thadious"), None).unwrap();
        add(&mut r, c.clone(), "thadious");
        assert_eq!(r.resolve_targets("@all hi"), vec![ParticipantId::new("thadious")]);
        assert_eq!(r.resolve_targets("hi"), vec![ParticipantId::new("thadious")]);
        assert_eq!(r.resolve_targets("@thadious-2 hi"), vec![c.id.clone()]);
        let snapshot = r.snapshot();
        let json = serde_json::to_value(&snapshot).unwrap();
        assert!(json["agentCopies"].is_object());
        let roster = snapshot.participants.iter().map(|p| Arc::new(ScriptedParticipant::from_config(p.clone())) as Arc<dyn crate::Participant>).collect();
        let back = Room::restore(roster, serde_json::from_value(json).unwrap());
        assert_eq!(back.copy_of(&c.id), Some(&ParticipantId::new("thadious")));
        let mut back = back;
        back.remove_participant(&c.id);
        assert!(back.agent_copies().is_empty());
    }

    #[test]
    fn an_older_snapshot_without_copies_still_loads() {
        let r = room(&["thadious"]);
        let mut json = serde_json::to_value(r.snapshot()).unwrap();
        json.as_object_mut().unwrap().remove("agentCopies");
        let snapshot: crate::RoomSnapshot = serde_json::from_value(json).unwrap();
        assert!(snapshot.agent_copies.is_empty());
    }
}
