//! The brief in words: "catch me up", and the one posted each morning.

use super::{short, Card, Home, NeedKind, DAY_MS};
use crate::alfred::board::Need;
use crate::alfred::interruptions::next_local;
use crate::alfred::policy::Attention;
use crate::personal::{controls::has_work, now, EventSource, EventState, OutsideSource, PersonalAssistant, PersonalEvent};
use crate::personal_worker::{notify, reply_details::is_voice_request};

const MAX_CHARS: usize = 600;
/// Left free for "And 3 more." and the counts.
const TAIL_CHARS: usize = 80;
const SPOKEN_NEEDS: usize = 3;

/// The brief, and whether it repeats anything agents wrote.
pub(super) fn words(home: &Home, name: &str, spoken: bool) -> (String, bool) {
    let number = |n: usize| match n {
        2 => "Two".into(), 3 => "Three".into(), 4 => "Four".into(), 5 => "Five".into(), 6 => "Six".into(),
        7 => "Seven".into(), 8 => "Eight".into(), 9 => "Nine".into(), 10 => "Ten".into(), n => n.to_string(),
    };
    let waiting = home.jobs.iter().filter(|job| job.needs_you).count();
    let extra = home.jobs.iter().filter(|job| job.needs_you && !job.listed_in_needs).count();
    let needs = home.needs.len() + extra + home.activity.as_ref().map_or(0, |a| a.needs_you);
    let mut out: String = match needs {
        0 => "Nothing needs you right now.".into(),
        1 => "One thing needs you".into(),
        n => format!("{} things need you", number(n)),
    };
    if needs > 0 {
        out.push(if spoken { '.' } else { ':' });
    }
    if let Some(activity) = &home.activity {
        out.push(' ');
        out.push_str(&activity.text);
    }
    if let Some(job) = home.jobs.first() {
        out.push_str(&format!(" {} delegated task{} ({} need{} attention). {} — {}.", home.jobs.len(), if home.jobs.len() == 1 { "" } else { "s" }, waiting, if waiting == 1 { "s" } else { "" }, short(&job.title, 64), job.status));
    }
    let mut said = 0;
    for need in &home.needs {
        let (lead, what) = match &need.need {
            NeedKind::Waiting => ("Open this thread".to_owned(), &need.thread_title),
            NeedKind::Thread { need: Need::Approval { who, title, .. } } => (format!("{who} needs your OK"), title),
            NeedKind::Thread { need: Need::Question { who, title, .. } } => (format!("{who} asks"), title),
            NeedKind::Alfred { decision_kind: crate::personal::DecisionKind::HandOff, title, .. } => ("Only you can do this step".to_owned(), title),
            NeedKind::Alfred { title, .. } => (format!("{name} needs your OK"), title),
        };
        let what = short(what, 80);
        let what = what.trim_end_matches(['.', '!', ':']);
        // Read aloud, a comma follows the title, so its question mark goes too.
        let what = if spoken { what.trim_end_matches(['.', '!', ':', '?']) } else { what };
        let place = if matches!(need.need, NeedKind::Waiting) { String::new() } else { short(&need.thread_title, 40) };
        let item = match (spoken, place.is_empty()) {
            (false, false) => format!(" {lead}: “{what}” ({place})."),
            (false, true) => format!(" {lead}: “{what}”."),
            (true, false) => format!(" {lead}: {what}, in {place}."),
            (true, true) => format!(" {lead}: {what}."),
        };
        if (spoken && said == SPOKEN_NEEDS) || (said > 0 && out.chars().count() + item.chars().count() > MAX_CHARS - TAIL_CHARS) {
            break;
        }
        out.push_str(&item);
        said += 1;
    }
    if said < home.needs.len() {
        out.push_str(&format!(" And {} more.", home.needs.len() - said));
    }
    let failed = home.finished.iter().filter(|w| w.failed).count();
    let counts: Vec<String> = [(home.finished.len() - failed, "finished"), (failed, "failed"), (home.running.len(), "running")]
        .into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    match counts.split_last() {
        None if home.needs.is_empty() && home.jobs.is_empty() && home.activity.is_none() => out.push_str(" Nothing is running."),
        None => {}
        Some((last, rest)) if spoken && !rest.is_empty() => out.push_str(&format!(" {} and {last}.", rest.join(", "))),
        Some(_) => out.push_str(&format!(" {}.", counts.join(". "))),
    }
    (out, !home.needs.is_empty() || !home.jobs.is_empty())
}

/// Lower case words with single spaces and no punctuation.
fn plain(text: &str) -> String {
    text.to_lowercase().replace('’', "'")
        .split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// "Brief" or "a status report" asks for the brief, unless it answers a question.
pub(super) fn could_be_an_answer(text: &str, name: &str) -> bool {
    const COURTESY: &[&str] = &["please", "pls", "thanks", "thank you", "hey", "hi", "hello", "ok", "okay", "so", "alright"];
    let (mut said, name) = (plain(text), plain(name));
    while let Some(shorter) = COURTESY.iter().copied().chain([name.as_str()]).find_map(|word| {
        said.strip_prefix(word).and_then(|s| s.strip_prefix(' ')).or_else(|| said.strip_suffix(word)?.strip_suffix(' '))
    }) {
        said = shorter.to_owned();
    }
    matches!(said.as_str(), "brief" | "briefing") || matches!(said.split(' ').next(), Some("a" | "an" | "the"))
}

/// His last words before this message were a question.
fn just_asked(assistant: &PersonalAssistant, event_id: &str) -> bool {
    let before = assistant.messages.iter().position(|m| m.event_id.as_deref() == Some(event_id)).unwrap_or(assistant.messages.len());
    assistant.messages[..before].iter().rev()
        .take_while(|m| m.at > assistant.conversation_from)
        .find(|m| m.role == "assistant")
        // Closing marks or an emoji can follow the question mark.
        .is_some_and(|m| m.text.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '?').ends_with('?'))
}

/// The whole message only asks what is going on. Naming a thread or asking for
/// anything else goes to the model.
pub(super) fn asks_to_catch_up(text: &str, name: &str) -> bool {
    const ASKS: &[&str] = &[
        "catch me up", "catch up", "what did i miss", "what have i missed", "what's new", "whats new", "what is new",
        "brief me", "brief", "briefing", "what needs me", "what needs my attention",
        "does anything need me", "anything need me", "is there anything that needs me",
        "status update", "status report", "an update", "quick update", "update me",
        "what's running", "whats running", "what is running", "what are you running",
    ];
    const BEFORE: &[&str] = &["please", "pls", "hey", "hi", "hello", "ok", "okay", "so", "alright", "good morning", "morning", "can you", "could you", "would you", "will you",
        "show me", "show", "give me", "read me", "can i get", "can i see", "let's see", "my", "the", "a", "quick", "daily", "today's"];
    const AFTER: &[&str] = &["please", "pls", "thanks", "thank you", "today", "right now", "now", "this morning", "on everything"];
    if text.chars().count() > 100 || text.contains(['"', '“', '`', '>']) {
        return false;
    }
    let (mut said, name) = (plain(text), plain(name));
    loop {
        if ASKS.contains(&said.as_str()) {
            return true;
        }
        let shorter = BEFORE.iter().copied().chain([name.as_str()])
            .find_map(|word| said.strip_prefix(word)?.strip_prefix(' '))
            .or_else(|| AFTER.iter().copied().chain([name.as_str()]).find_map(|word| said.strip_suffix(word)?.strip_suffix(' ')));
        match shorter {
            Some(shorter) => said = shorter.to_owned(),
            None => return false,
        }
    }
}

/// Append the brief as a card. Agents' words in it stay quoted evidence.
pub(super) fn post(assistant: &mut PersonalAssistant, text: String, outside: bool, event_id: Option<String>, at: u64) {
    assistant.post("assistant", "chat", text, None, event_id, at);
    if let Some(message) = assistant.messages.last_mut() {
        message.card = Some(Card::Brief);
        message.outside = outside.then_some(OutsideSource::Report);
    }
}

/// "08:30" as minutes since midnight.
pub(super) fn minutes(at: &str) -> Option<u32> {
    let (hour, minute) = at.trim().split_once(':')?;
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// The local day whose brief had nothing to say at its time, saved on the assistant.
const QUIET_DAY: &str = "alfredQuietBriefDay";
const LOOK_AGAIN_MS: u64 = 5 * 60_000;

/// One brief a local day, at the set time or as soon after as the service is up.
/// On a quiet morning it waits for the first thing in a thread that needs the user.
pub(super) fn tick(
    assistant: &mut PersonalAssistant,
    at: u64,
    board: impl FnOnce(&PersonalAssistant, u64) -> Result<Home, String>,
) -> Option<u64> {
    if assistant.paused || assistant.archived_at.is_some() {
        return None;
    }
    let policy = assistant.policy.as_ref().filter(|p| p.brief.on)?;
    let today = assistant.local_day_start(at);
    // The wall clock, not hours since midnight, so summer time keeps the set time.
    let (zone, time) = (assistant.time_zone(), minutes(&policy.brief.at)?);
    let due = next_local(&zone, time, today.saturating_sub(1), false)?;
    if at < due {
        return Some(due);
    }
    let next = next_local(&zone, time, at, false)?;
    // Half a day of slack, so a clock change doesn't post a second one.
    if policy.last_brief_day.saturating_add(DAY_MS / 2) > today {
        return Some(next);
    }
    let attention = policy.attention;
    let Ok(home) = board(assistant, due.saturating_sub(LOOK_AGAIN_MS)) else { return Some(at + 60_000) };
    let quiet = assistant.extra.get(QUIET_DAY).and_then(serde_json::Value::as_u64) == Some(today);
    let nothing = if quiet {
        // What he asks for himself is already in the chat, where he asked it.
        home.activity.as_ref().is_none_or(|a| a.needs_you == 0)
            && home.needs.iter().all(|need| matches!(need.need, NeedKind::Alfred { .. }))
    } else {
        home.is_empty()
    };
    if nothing {
        if !quiet { assistant.extra.insert(QUIET_DAY.into(), today.into()); }
        return Some(next.min(at + LOOK_AGAIN_MS));
    }
    assistant.extra.remove(QUIET_DAY);
    {
        let (text, outside) = words(&home, &assistant.name, false);
        post(assistant, text, outside, None, at);
        // Later in the day, what needs the user sends its own notice.
        if !quiet && attention != Attention::Asked && notify::quiet_until(assistant, at).is_none() {
            // Host words only: notices can be texted and collected into chat.
            let fingerprint = format!("brief:{today}");
            if notify::notify(assistant, "Your daily brief is ready.".into(), None, false, fingerprint, at) {
                if let Some(notice) = assistant.notices.last_mut() {
                    notice.deliver_at = at;
                }
            }
        }
    }
    if let Some(policy) = assistant.policy.as_mut() {
        policy.last_brief_day = today;
    }
    Some(next)
}

/// The brief asked for as a checked chat turn, read before the record is locked.
pub(crate) struct Asked {
    pub empty: bool,
    text: String,
    outside: bool,
}

impl Asked {
    pub fn post(self, assistant: &mut PersonalAssistant, event_id: &str, at: u64) {
        post(assistant, self.text, self.outside, Some(event_id.to_owned()), at);
    }
}

impl crate::Host {
    /// None when the board can't be read.
    pub(crate) fn asked_brief(&self, assistant_id: &str) -> Option<Asked> {
        let assistant = self.personal_get(assistant_id).ok()?;
        let home = self.current_home(&assistant, now()).ok()?;
        let (text, outside) = words(&home, &assistant.name, false);
        Some(Asked { empty: home.is_empty(), text, outside })
    }

    pub(super) fn catch_up(&self, assistant: &PersonalAssistant, event: &PersonalEvent, text: &str) -> Result<bool, String> {
        if event.saved_reply.is_some()
            || !matches!(&event.source, EventSource::Human { text: source, .. } if source == text)
            || !asks_to_catch_up(text, &assistant.name)
            || (could_be_an_answer(text, &assistant.name) && just_asked(assistant, &event.id))
            // "Status update" can also be the title Alfred just asked for.
            || assistant.pending_handoffs.iter().any(|draft| {
                draft.missing == crate::personal_handoff::HandoffSlot::Thread
                    && draft.destination.as_ref().is_some_and(|d| d.new_thread && d.new_thread_title.is_none())
            })
        {
            return Ok(false);
        }
        // A board that can't be read leaves the question to the model.
        let Ok(home) = self.current_home(assistant, now()) else { return Ok(false) };
        // The brief leaves out his own work. That matters when it would say nothing
        // is running, or when what is running is the question.
        if has_work(assistant) && (home.is_empty() || plain(text).split(' ').any(|word| word == "running")) {
            return Ok(false);
        }
        let spoken = is_voice_request(&event.request_id);
        self.change_assistant(&assistant.id, |assistant| {
            if !assistant.events.iter().any(|e| e.id == event.id && e.state == EventState::Processing) {
                return Ok(());
            }
            let at = now();
            let (text, outside) = words(&home, &assistant.name, spoken);
            post(assistant, text, outside, Some(event.id.clone()), at);
            if let Some(saved) = assistant.events.iter_mut().find(|e| e.id == event.id) {
                saved.state = EventState::Done;
            }
            Ok(())
        })?;
        Ok(true)
    }
}
