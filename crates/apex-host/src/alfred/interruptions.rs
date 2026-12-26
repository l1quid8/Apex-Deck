//! When Alfred may interrupt. One pure decision covers every unasked message,
//! notice, push and text; one sweep retires what has already been answered.

use apex_core::{RoomEvent, Speaker};
use jiff::{civil, tz::{Offset, TimeZone}, Timestamp};

use super::policy::{Attention, Policy};
use crate::assistant_tasks::{AssistantTask, TaskAttempt, TaskStatus as JobStatus};
use crate::personal::{DecisionStatus, Notice, PersonalAssistant, PersonalMessage, TaskStatus};
use crate::personal_responsibilities::DecisionStatus as WatchStatus;
use crate::personal_worker::notify::{self, ACTIVE_MS, DIGEST_MS};

/// A text this soon after the user asked is a reply, which quiet hours don't hold.
const REPLY_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An answer needed for something the user set going, or a watch's question.
    OwnAsk,
    /// A watch or repeating check the user created.
    Watch,
    /// A reminder the user set.
    Reminder,
    /// An agent in any thread asks for approval or an answer.
    Need,
    /// Work blocked, failed or about to miss its time.
    Trouble,
    Finished,
    Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    Now,
    Digest(u64),
    Hold(u64),
    /// Not said or sent; it stays visible in the chat home only.
    Drop,
}

pub(crate) fn speaks(attention: Attention, kind: Kind) -> bool {
    match attention {
        Attention::Posted => true,
        Attention::Needed => !matches!(kind, Kind::Finished | Kind::Progress),
        Attention::Asked => matches!(kind, Kind::OwnAsk | Kind::Watch | Kind::Reminder),
    }
}

/// When quiet hours let this go, if they hold it at `at`.
pub(crate) fn held_until(policy: &Policy, quiet: &Quiet, kind: Kind, urgent: bool, at: u64) -> Option<u64> {
    let through = policy.urgent_through_quiet && urgent && matches!(kind, Kind::OwnAsk | Kind::Need | Kind::Trouble);
    quiet.until(at).filter(|_| !through)
}

pub(crate) fn decide(policy: &Policy, quiet: &Quiet, kind: Kind, urgent: bool, now: u64) -> Delivery {
    if !speaks(policy.attention, kind) {
        return Delivery::Drop;
    }
    let at = if urgent { now } else { now + DIGEST_MS };
    match held_until(policy, quiet, kind, urgent, at) {
        Some(end) => Delivery::Hold(end),
        None if urgent => Delivery::Now,
        None => Delivery::Digest(at),
    }
}

pub(crate) fn policy_of(assistant: &PersonalAssistant) -> Policy {
    assistant.policy.clone().unwrap_or_default()
}

/// The saved zone when it names one, so summer time is right; else the offset the device sent.
pub(crate) fn time_zone(name: &str, offset_minutes: i32) -> TimeZone {
    let name = name.trim();
    if !name.is_empty() && !name.eq_ignore_ascii_case("utc") {
        if let Ok(zone) = TimeZone::get(name) {
            return zone;
        }
    }
    TimeZone::fixed(Offset::from_seconds(offset_minutes.clamp(-14 * 60, 14 * 60) * 60).unwrap_or(Offset::UTC))
}

pub(super) fn zoned(zone: &TimeZone, at: u64) -> jiff::Zoned {
    i64::try_from(at).ok().and_then(|at| Timestamp::from_millisecond(at).ok()).unwrap_or(Timestamp::UNIX_EPOCH).to_zoned(zone.clone())
}

fn millis(at: Timestamp) -> u64 {
    u64::try_from(at.as_millisecond()).unwrap_or(0)
}

/// Local wall-clock minutes since midnight.
pub(crate) fn local_minutes(zone: &TimeZone, at: u64) -> u32 {
    let local = zoned(zone, at);
    u32::from(local.hour().unsigned_abs()) * 60 + u32::from(local.minute().unsigned_abs())
}

/// When the local day holding `at` began.
pub(crate) fn day_start(zone: &TimeZone, at: u64) -> u64 {
    zoned(zone, at).start_of_day().map(|start| millis(start.timestamp())).unwrap_or(0)
}

/// The next time after `after` that the local clock reads `minutes`. A repeated
/// hour counts twice only with `both`: a daily schedule must not run twice.
pub(crate) fn next_local(zone: &TimeZone, minutes: u32, after: u64, both: bool) -> Option<u64> {
    let time = civil::Time::new((minutes / 60 % 24) as i8, (minutes % 60) as i8, 0, 0).ok()?;
    let mut date: civil::Date = zoned(zone, after).date();
    for _ in 0..3 {
        let local = zone.to_ambiguous_timestamp(date.to_datetime(time));
        let first = local.clone().compatible().ok().map(millis);
        let second = if both { local.later().ok().map(millis) } else { None };
        if let Some(found) = first.into_iter().chain(second).filter(|at| *at > after).min() {
            return Some(found);
        }
        date = date.tomorrow().ok()?;
    }
    None
}

/// Quiet hours on the user's own clock.
pub(crate) struct Quiet {
    hours: Option<(u32, u32)>,
    zone: TimeZone,
}

impl Quiet {
    pub(crate) fn of(assistant: &PersonalAssistant) -> Self {
        let hours = assistant.quiet_hours.as_ref()
            .and_then(|quiet| Some((notify::minutes(&quiet.start)?, notify::minutes(&quiet.end)?)))
            .filter(|(start, end)| start != end);
        Self { hours, zone: time_zone(&assistant.timezone, assistant.utc_offset_minutes) }
    }

    /// When quiet hours end, if `at` falls inside them.
    pub(crate) fn until(&self, at: u64) -> Option<u64> {
        let (start, end) = self.hours?;
        let inside = |at: u64| {
            let now = local_minutes(&self.zone, at);
            if start < end { now >= start && now < end } else { now >= start || now < end }
        };
        if !inside(at) {
            return None;
        }
        let close = next_local(&self.zone, end, at, true)?;
        // A clock change can leave the window early: a skipped end time, or a repeated hour before the start.
        let from = Timestamp::from_millisecond(i64::try_from(at).ok()?).ok()?;
        let early = self.zone.following(from)
            .map(|change| millis(change.timestamp()))
            .take_while(|change| *change < close)
            .find(|change| !inside(*change));
        Some(early.unwrap_or(close))
    }
}

/// What a saved notice is about, read from the fingerprint its writer gave it.
pub(crate) fn kind_of(assistant: &PersonalAssistant, fingerprint: &str, urgent: bool) -> Kind {
    let (prefix, rest) = fingerprint.split_once(':').unwrap_or((fingerprint, ""));
    let task = || rest.split(':').next().and_then(|id| assistant.tasks.iter().find(|task| task.id == id));
    let repeats = || task().is_some_and(|task| {
        task.operation.as_ref().and_then(|op| op.plan.as_ref()).is_some_and(|plan| plan.every_ms.is_some())
    });
    match prefix {
        "decision" | "worker-question" | "job-needs" | "thread-own" | "watch-ask" | "remote-question" | "remote-needs" => Kind::OwnAsk,
        "thread-need" => Kind::Need,
        "met" | "last" | "watch" => Kind::Watch,
        "todo-reminder" | "brief" => Kind::Reminder,
        "failed" if repeats() => Kind::Watch,
        "deadline" | "blocked" | "failed" | "at-risk" | "watchdog" | "job-failed" | "remote-failed" | "remote-expired" => Kind::Trouble,
        "job-done" | "remote-done" | "consolidated" => Kind::Finished,
        "progress" => Kind::Progress,
        "result" if repeats() => Kind::Watch,
        "result" if task().is_some_and(|task| task.status == TaskStatus::Failed) => Kind::Trouble,
        "result" => Kind::Finished,
        _ if urgent => Kind::Need,
        _ => Kind::Finished,
    }
}

/// `thread-need:{thread}:{request}:{at}` back into its thread and request.
fn thread_target(rest: &str) -> Option<(&str, &str)> {
    rest.rsplit_once(':')?.0.rsplit_once(':')
}

/// Tell the user a delegated job ended, if their setting wants that kind of news.
pub(crate) fn job_report(assistant: &mut PersonalAssistant, task: &AssistantTask, attempt: &TaskAttempt, at: u64) {
    // The watchdog speaks for the attempts it ended itself.
    if matches!(attempt.result.as_deref(), Some(crate::assistant_watchdog::RESTARTED_RESULT | crate::assistant_git::SAVE_TOO_LONG)) {
        return;
    }
    let (prefix, words, urgent) = match attempt.status {
        JobStatus::NeedsYou => ("job-needs", "A job needs you", true),
        JobStatus::Failed | JobStatus::Interrupted => ("job-failed", "A job didn't finish", true),
        JobStatus::ReadyForReview | JobStatus::Done => ("job-done", "A job is done", false),
        _ => return,
    };
    let asked: String = task.original_request.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    notify::notify(assistant, format!("{words}: {asked}"), Some(task.id.clone()), urgent, format!("{prefix}:{}:{}", task.id, attempt.run_id), at);
}

/// The same news about a job on another machine. `receipt` names the run it is about.
pub(crate) fn remote_job_report(assistant: &mut PersonalAssistant, job: &str, machine: &str, receipt: &str, outcome: Option<JobStatus>, at: u64) -> bool {
    let (prefix, words, urgent) = match outcome {
        Some(JobStatus::NeedsYou) => ("remote-needs", "needs you", true),
        Some(JobStatus::Failed | JobStatus::Interrupted) => ("remote-failed", "didn't finish", true),
        Some(JobStatus::ReadyForReview | JobStatus::Done) => ("remote-done", "is done", false),
        _ => return false,
    };
    let Some(saved) = assistant.remote_jobs.iter().find(|saved| saved.id == job) else { return false };
    let asked: String = saved.original_request.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    notify::notify(assistant, format!("A job on {machine} {words}: {asked}"), Some(job.to_owned()), urgent, format!("{prefix}:{job}:{receipt}"), at)
}

/// Whatever a watch wrote since `since` messages were counted is a hit.
pub(crate) fn watch_messages(assistant: &mut PersonalAssistant, since: u64, at: u64) {
    let count = assistant.counters.message.saturating_sub(since) as usize;
    let new: Vec<(String, String)> = assistant.messages.iter().rev().take(count).rev()
        .map(|message| (message.id.clone(), message.text.chars().take(240).collect()))
        .collect();
    for (id, text) in new {
        let asks = assistant.responsibilities.iter().any(|watch| {
            watch.decision.as_ref().is_some_and(|decision| decision.message_id == id && decision.status == WatchStatus::Pending)
        });
        let prefix = if asks { "watch-ask" } else { "watch" };
        notify::notify(assistant, text, None, asks, format!("{prefix}:{id}"), at);
    }
}

/// Whether a text waits for quiet hours to end. A prompt reply never does.
pub(crate) fn holds_text(assistant: &PersonalAssistant, message: &PersonalMessage, asked_at: Option<u64>, now: u64) -> bool {
    if Quiet::of(assistant).until(now).is_none() || asked_at.is_some_and(|asked| message.at.saturating_sub(asked) <= REPLY_MS) {
        return false;
    }
    let urgent = message.kind == "approval"
        || assistant.notices.iter().any(|n| n.urgent && n.at == message.at && n.task_id == message.task_id);
    !(urgent && policy_of(assistant).urgent_through_quiet)
}

impl crate::Host {
    /// Whether the thing a notice is about has been answered, fixed or removed.
    fn notice_answered(&self, assistant: &PersonalAssistant, notice: &Notice) -> bool {
        if let Some(question) = &notice.question {
            return self.pending_worker_question(&assistant.host_id, &assistant.id, question).is_none();
        }
        let Some((prefix, rest)) = notice.fingerprint.split_once(':') else { return false };
        let task = || assistant.tasks.iter().find(|task| task.id == rest);
        match prefix {
            "decision" => !assistant.tasks.iter().any(|task| {
                task.decision.as_ref().is_some_and(|d| d.id == rest && d.status == DecisionStatus::Open)
            }),
            "blocked" => task().is_none_or(|task| task.status != TaskStatus::Blocked),
            "at-risk" => task().is_none_or(|task| task.status.settled()),
            "deadline" | "failed" => task().is_none_or(|task| matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled)),
            "job-needs" | "job-failed" | "job-done" | "watchdog" => {
                let Some((id, run)) = rest.split_once(':') else { return false };
                let Ok(found) = self.assistant_tasks.get(id) else { return false };
                let Some(job) = found else { return true };
                matches!(job.status, JobStatus::Done | JobStatus::Cancelled)
                    || (run != "restart" && job.attempts.last().is_some_and(|latest| latest.run_id != run))
                    || (prefix == "job-needs" && job.status != JobStatus::NeedsYou)
                    || (prefix == "watchdog" && job.status == JobStatus::ReadyForReview)
                    || (prefix == "watchdog" && run == "restart" && job.status == JobStatus::Running)
            }
            // Another machine's job isn't in this machine's own list.
            "remote-needs" | "remote-failed" | "remote-done" => {
                let id = notice.task_id.as_deref().unwrap_or_default();
                let Some(job) = assistant.remote_jobs.iter().find(|job| job.id == id) else { return true };
                matches!(job.machine_status, Some(JobStatus::Done | JobStatus::Cancelled))
                    || (prefix == "remote-needs" && job.machine_status.is_some_and(|status| status != JobStatus::NeedsYou))
            }
            "thread-need" | "thread-own" => thread_target(rest)
                .is_some_and(|(thread, request)| !self.handle(thread).is_ok_and(|handle| handle.waits_for(request))
                    || !self.can_notify_thread(assistant, thread)),
            "watch-ask" => !assistant.responsibilities.iter().any(|watch| {
                watch.decision.as_ref().is_some_and(|d| d.message_id == rest && d.status == WatchStatus::Pending)
            }),
            _ => false,
        }
    }

    /// Answered anywhere means cleared everywhere: nothing more is sent or counted.
    pub(crate) fn settle_notices(&self, assistant: &mut PersonalAssistant, at: u64) {
        let answered: Vec<String> = assistant.notices.iter()
            .filter(|notice| notice.seen_at.is_none() && self.notice_answered(assistant, notice))
            .map(|notice| notice.id.clone())
            .collect();
        for notice in assistant.notices.iter_mut().filter(|notice| answered.contains(&notice.id)) {
            notice.delivered_at.get_or_insert(at);
            notice.seen_at = Some(at);
        }
    }

    /// Requests reach Alfred as they happen. The thread's own card already shows them in Deck.
    pub(crate) fn interruptions_room_event(&self, room: &str, event: &RoomEvent) {
        let asked = match event {
            RoomEvent::ApprovalRequested { id, request, .. } => Some((id, request, false)),
            RoomEvent::QuestionRequested { id, request, .. } => Some((id, request, true)),
            RoomEvent::ApprovalResolved { .. } | RoomEvent::QuestionResolved { .. } => None,
            RoomEvent::Stopped => {
                self.personal_wake.notify_one();
                return;
            }
            _ => return,
        };
        let Ok(Some(document)) = self.store().personal() else { return };
        let active: Vec<(String, u64)> = document.assistants.iter()
            .filter(|a| a.archived_at.is_none()).map(|a| (a.id.clone(), a.revision)).collect();
        if active.is_empty() {
            return;
        }
        match asked {
            Some((agent, request, question)) => {
                if let Err(error) = self.thread_asks(room, agent.as_str(), request, question) {
                    eprintln!("Personal assistant: could not note a thread's request: {error}");
                }
            }
            None => self.personal_wake.notify_one(),
        }
        // The chat home lists what is waiting, so it looks again even when nothing was saved.
        for (id, revision) in active {
            self.emit_personal_changed(&id, revision);
        }
    }

    fn can_notify_thread(&self, assistant: &PersonalAssistant, room: &str) -> bool {
        use crate::personal_worker::rooms::{can_auto_read_context, STATUS};
        // Read lookup verifies local ownership and the protected room record.
        !assistant.paused && assistant.archived_at.is_none()
            && self.personal_room_operation_target(assistant, room, STATUS)
                .is_ok_and(|target| can_auto_read_context(assistant, &target, STATUS, ""))
    }

    fn thread_asks(&self, room: &str, agent: &str, request: &str, question: bool) -> Result<(), String> {
        let lineage = self.assistant_tasks.execution(room).ok().flatten()
            .and_then(|entry| self.assistant_tasks.get(&entry.task_id).ok().flatten())
            .and_then(|task| task.lineage);
        // A delegated job's question already has its own notice and phone alert.
        if question && lineage.is_some() {
            return Ok(());
        }
        let owner = lineage.map(|lineage| lineage.assistant);
        let who = self.agent_names(room, &[agent.to_owned()]).pop().unwrap_or_else(|| "An agent".into());
        let title = self.thread_title(room).unwrap_or_else(|| "a thread".into());
        let text = if question { format!("{who} has a question for you in {title}.") } else { format!("{who} needs your OK in {title}.") };
        let typed_here = self.handle(room).ok().and_then(|handle| {
            handle.checkpoint.lock().unwrap().snapshot.transcript.iter().rev()
                .find(|message| message.speaker == Speaker::Human).and_then(|message| message.at)
        });
        let now = crate::personal::now();
        self.change_personal(|assistants| {
            let ours = |a: &PersonalAssistant| {
                owner.as_ref().is_none_or(|o| o.assistant_id == a.id && o.host_id == a.host_id)
                    && self.can_notify_thread(a, room)
            };
            // One thing, one notice: the assistant that can text takes it.
            let Some(index) = assistants.iter().position(|a| a.sendblue().enabled && ours(a))
                .or_else(|| assistants.iter().position(ours)) else { return Ok(()) };
            let assistant = &mut assistants[index];
            let (prefix, kind) = if owner.is_some() { ("thread-own", Kind::OwnAsk) } else { ("thread-need", Kind::Need) };
            let tag = format!("{prefix}:{room}:{request}:");
            let noted = assistant.notices.iter()
                .any(|n| n.fingerprint.starts_with(&tag) && (n.delivered_at.is_none() || now.saturating_sub(n.at) < ACTIVE_MS));
            if noted || !speaks(policy_of(assistant).attention, kind) {
                return Ok(());
            }
            let typed_to_me = assistant.messages.iter().rev().find(|m| m.role == "human").map(|m| m.at);
            if notify::notify(assistant, text, None, true, format!("{tag}{now}"), now) {
                // They were just at the keyboard, so give them a moment before texting.
                if let Some(after) = typed_here.max(typed_to_me).map(|at| at + ACTIVE_MS).filter(|after| *after > now) {
                    if let Some(notice) = assistant.notices.last_mut() {
                        notice.deliver_at = notice.deliver_at.max(after);
                    }
                }
                assistant.revision += 1;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::QuietHours;
    use Kind::{Finished, Need, OwnAsk, Progress, Reminder, Trouble, Watch};

    const HOUR: u64 = 3_600_000;

    fn blank() -> PersonalAssistant {
        serde_json::from_value(serde_json::json!({
            "id": "asst-1", "name": "A", "style": "", "hostId": "h", "profile": null, "allowedFolders": [],
            "paused": false, "revision": 1, "createdAt": 0, "counters": {"message":0,"event":0,"task":0,"decision":0},
            "messages": [], "events": [], "tasks": []
        })).unwrap()
    }

    #[tokio::test]
    async fn thread_notices_require_active_local_status_access() {
        use crate::personal::permissions::{Capability, GrantMode, Scope};
        let root = std::env::temp_dir().join(format!("alfred-notice-{}-{}", std::process::id(), crate::personal::now()));
        let host = crate::Host::new(crate::HostPaths { data: root.clone(), downloads: None }, tokio::runtime::Handle::current());
        std::fs::write(root.join("host-id"), "h").unwrap();
        host.chat_create("chat".into(), Some("Standalone".into()), vec![], Default::default()).unwrap();
        let mut a = blank();
        assert!(host.can_notify_thread(&a, "chat"));
        a.paused = true;
        assert!(!host.can_notify_thread(&a, "chat"));
        a.paused = false;
        a.host_id = "other".into();
        assert!(!host.can_notify_thread(&a, "chat"));
        a.host_id = "h".into();
        let scope = Scope::Thread { host:"h".into(), cwd:String::new(), thread:"chat".into() };
        a.permissions.set(Capability::StatusRead, scope, GrantMode::Ask, false).unwrap();
        assert!(!host.can_notify_thread(&a, "chat"));
        let _ = std::fs::remove_dir_all(root);
    }

    fn quiet(start: &str, end: &str, zone: &str, offset: i32) -> Quiet {
        let mut a = blank();
        a.quiet_hours = Some(QuietHours { start: start.into(), end: end.into() });
        a.timezone = zone.into();
        a.utc_offset_minutes = offset;
        Quiet::of(&a)
    }

    fn utc(text: &str) -> u64 {
        millis(text.parse().unwrap())
    }

    #[test]
    fn every_level_kind_urgency_and_quiet_choice() {
        let off = Quiet { hours: None, zone: TimeZone::UTC };
        let night = quiet("22:00", "07:00", "UTC", 0);
        let (day, late, end) = (12 * HOUR, 23 * HOUR, 31 * HOUR);
        let kinds = [OwnAsk, Watch, Reminder, Need, Trouble, Finished, Progress];
        for attention in [Attention::Asked, Attention::Needed, Attention::Posted] {
            for (index, kind) in kinds.into_iter().enumerate() {
                // Asked hears the first three, Needed the first five, Posted all seven.
                let heard = index < match attention { Attention::Asked => 3, Attention::Needed => 5, Attention::Posted => 7 };
                for urgent in [true, false] {
                    for through in [true, false] {
                        let policy = Policy { attention, urgent_through_quiet: through, ..Default::default() };
                        let case = format!("{attention:?} {kind:?} urgent {urgent} through {through}");
                        let open = if urgent { Delivery::Now } else { Delivery::Digest(day + DIGEST_MS) };
                        assert_eq!(decide(&policy, &off, kind, urgent, day), if heard { open } else { Delivery::Drop }, "{case}");
                        assert_eq!(decide(&policy, &night, kind, urgent, day), if heard { open } else { Delivery::Drop }, "{case}");
                        let breaks = through && urgent && matches!(kind, OwnAsk | Need | Trouble);
                        let at_night = if !heard { Delivery::Drop } else if breaks { Delivery::Now } else { Delivery::Hold(end) };
                        assert_eq!(decide(&policy, &night, kind, urgent, late), at_night, "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_digest_that_would_land_in_quiet_hours_is_held() {
        let night = quiet("22:00", "07:00", "UTC", 0);
        let policy = Policy { attention: Attention::Posted, ..Default::default() };
        assert_eq!(decide(&policy, &night, Finished, false, 22 * HOUR - 60_000), Delivery::Hold(31 * HOUR));
    }

    #[test]
    fn quiet_hours_cross_midnight_and_end_on_the_minute() {
        let night = quiet("22:00", "07:00", "UTC", 0);
        assert_eq!(night.until(22 * HOUR - 1), None);
        assert_eq!(night.until(22 * HOUR), Some(31 * HOUR));
        assert_eq!(night.until(24 * HOUR + 30_000), Some(31 * HOUR));
        assert_eq!(night.until(31 * HOUR), None);
        assert_eq!(quiet("07:00", "07:00", "UTC", 0).until(7 * HOUR), None);
    }

    #[test]
    fn a_sent_offset_applies_when_no_zone_is_named() {
        // 22:00 at UTC-5 is 03:00 UTC.
        let night = quiet("22:00", "07:00", "UTC", -300);
        assert_eq!(night.until(utc("2026-03-02T02:59:00Z")), None);
        assert_eq!(night.until(utc("2026-03-02T03:00:00Z")), Some(utc("2026-03-02T12:00:00Z")));
        let unknown = quiet("22:00", "07:00", "Nowhere/Town", 60);
        assert_eq!(unknown.until(utc("2026-03-02T21:00:00Z")), Some(utc("2026-03-03T06:00:00Z")));
    }

    #[test]
    fn a_named_zone_follows_summer_time_whatever_offset_was_saved() {
        let night = quiet("22:00", "07:00", "America/New_York", -300);
        // Clocks go forward on 8 March 2026, so 07:00 is an hour earlier in UTC.
        assert_eq!(night.until(utc("2026-03-07T05:00:00Z")), Some(utc("2026-03-07T12:00:00Z")));
        assert_eq!(night.until(utc("2026-03-08T05:00:00Z")), Some(utc("2026-03-08T11:00:00Z")));
        // And back on 1 November.
        assert_eq!(night.until(utc("2026-11-01T03:00:00Z")), Some(utc("2026-11-01T12:00:00Z")));
        let zone = time_zone("America/New_York", -300);
        assert_eq!(local_minutes(&zone, utc("2026-07-01T12:00:00Z")), 8 * 60);
        assert_eq!(day_start(&zone, utc("2026-07-01T12:00:00Z")), utc("2026-07-01T04:00:00Z"));
    }

    #[test]
    fn missing_and_repeated_hours_still_end_and_a_daily_time_runs_once() {
        let zone = time_zone("America/New_York", 0);
        // 02:30 does not exist on 8 March: it moves to 03:30.
        assert_eq!(next_local(&zone, 150, utc("2026-03-08T06:00:00Z"), false), Some(utc("2026-03-08T07:30:00Z")));
        // 01:30 happens twice on 1 November.
        let first = utc("2026-11-01T05:30:00Z");
        assert_eq!(next_local(&zone, 90, first, true), Some(utc("2026-11-01T06:30:00Z")));
        assert_eq!(next_local(&zone, 90, first, false), Some(utc("2026-11-02T06:30:00Z")));
    }

    #[test]
    fn a_clock_change_that_leaves_quiet_hours_ends_the_hold_then() {
        // 02:30 is skipped: at 07:00 UTC the clock jumps to 03:00, already past the end.
        let skipped = quiet("22:00", "02:30", "America/New_York", 0);
        assert_eq!(skipped.until(utc("2026-03-08T06:00:00Z")), Some(utc("2026-03-08T07:00:00Z")));
        // At 06:00 UTC the clock falls back to 01:00, before the start.
        let repeated = quiet("01:30", "03:00", "America/New_York", 0);
        assert_eq!(repeated.until(utc("2026-11-01T05:45:00Z")), Some(utc("2026-11-01T06:00:00Z")));
    }

    #[test]
    fn held_notices_go_once_together_and_answered_or_unwanted_ones_never_do() {
        let mut a = blank();
        a.quiet_hours = Some(QuietHours { start: "22:00".into(), end: "07:00".into() });
        assert!(notify::notify(&mut a, "Blocked: one".into(), None, true, "blocked:pt-1".into(), 23 * HOUR));
        assert!(notify::notify(&mut a, "Blocked: two".into(), None, true, "blocked:pt-2".into(), 24 * HOUR));
        assert!(notify::deliver_due(&mut a, 25 * HOUR).is_empty());
        // Saved and read back, as after a restart: the same things say nothing new.
        let mut a: PersonalAssistant = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert!(!notify::notify(&mut a, "Blocked: one".into(), None, true, "blocked:pt-1".into(), 26 * HOUR));
        assert_eq!(notify::deliver_due(&mut a, 31 * HOUR).len(), 2);
        assert!(notify::deliver_due(&mut a, 32 * HOUR).is_empty());
        // Attention turned down after it was queued: it is kept, not sent.
        assert!(notify::notify(&mut a, "Blocked: three".into(), None, true, "blocked:pt-3".into(), 47 * HOUR));
        a.policy = Some(Policy { attention: Attention::Asked, ..Default::default() });
        assert!(notify::deliver_due(&mut a, 55 * HOUR).is_empty());
        assert!(a.notices[2].seen_at.is_some());
    }

    #[test]
    fn quiet_hours_turned_on_later_also_hold_a_reminder() {
        let mut a = blank();
        a.notices.push(Notice {
            id: "pn-1".into(), text: "Reminder: cable".into(), task_id: Some("todo-1".into()), question: None, urgent: true,
            at: 0, deliver_at: 23 * HOUR, delivered_at: None, seen_at: None, fingerprint: "todo-reminder:todo-1:1".into(),
        });
        a.quiet_hours = Some(QuietHours { start: "22:00".into(), end: "07:00".into() });
        assert!(notify::deliver_due(&mut a, 23 * HOUR).is_empty());
        assert_eq!(a.notices[0].deliver_at, 31 * HOUR);
        assert_eq!(notify::deliver_due(&mut a, 31 * HOUR).len(), 1);
    }

    #[test]
    fn needed_keeps_finished_work_in_home_and_posted_digests_it() {
        let mut a = blank();
        assert!(notify::notify(&mut a, "A job is done: x".into(), None, false, "job-done:t:r".into(), HOUR));
        assert!(a.notices[0].seen_at.is_some() && notify::next_due(&a).is_none());
        a.policy = Some(Policy { attention: Attention::Posted, ..Default::default() });
        assert!(notify::notify(&mut a, "A job is done: y".into(), None, false, "job-done:u:r".into(), HOUR));
        assert_eq!(notify::next_due(&a), Some(HOUR + DIGEST_MS));
    }

    #[test]
    fn prompt_replies_are_texted_in_quiet_hours_and_late_news_waits() {
        let mut a = blank();
        a.quiet_hours = Some(QuietHours { start: "00:00".into(), end: "23:59".into() });
        a.post("assistant", "result", "Done".into(), None, None, HOUR);
        let message = a.messages[0].clone();
        assert!(!holds_text(&a, &message, Some(HOUR - 60_000), HOUR));
        assert!(holds_text(&a, &message, Some(0), HOUR));
        assert!(holds_text(&a, &message, None, HOUR));
    }
}
