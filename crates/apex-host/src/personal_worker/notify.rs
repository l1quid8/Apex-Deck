//! When the assistant brings something to the user. Checked in code, in
//! order: is it new (fingerprint), then `alfred::interruptions` (the user's
//! interruption setting, urgency, quiet hours and the digest).
//! Permission to notify is never permission to do anything else.

use crate::alfred::interruptions::{self, Delivery, Quiet};
use crate::personal::{Notice, PersonalAssistant, MAX_NOTICES};

/// Non-urgent notices wait this long so they can go out together.
pub const DIGEST_MS: u64 = 20 * 60 * 1000;
/// The user was just here: a notice about what they're looking at is noise.
pub(crate) const ACTIVE_MS: u64 = 2 * 60 * 1000;

pub(crate) fn minutes(hhmm: &str) -> Option<u32> {
    let (h, m) = hhmm.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// When quiet hours end, if `at` falls inside them.
pub fn quiet_until(assistant: &PersonalAssistant, at: u64) -> Option<u64> {
    Quiet::of(assistant).until(at)
}

/// Queue a notice unless it says nothing new. Returns whether it was queued.
pub fn notify(assistant: &mut PersonalAssistant, text: String, task_id: Option<String>, urgent: bool, fingerprint: String, now: u64) -> bool {
    save_notice(assistant, text, task_id, urgent, fingerprint, None, now)
}

pub(crate) fn save_notice(assistant: &mut PersonalAssistant, text: String, task_id: Option<String>, urgent: bool, fingerprint: String, question: Option<crate::personal_questions::WorkerQuestionNotice>, now: u64) -> bool {
    if assistant.notices.iter().any(|n| n.fingerprint == fingerprint) {
        return false;
    }
    let human_here = assistant.messages.iter().rev().find(|m| m.role == "human").is_some_and(|m| now.saturating_sub(m.at) < ACTIVE_MS);
    let kind = interruptions::kind_of(assistant, &fingerprint, urgent);
    let decided = interruptions::decide(&interruptions::policy_of(assistant), &Quiet::of(assistant), kind, urgent, now);
    let deliver_at = match decided {
        Delivery::Now | Delivery::Drop => now,
        Delivery::Digest(at) | Delivery::Hold(at) => at,
    };
    // Already on screen, or not wanted: record it so it isn't repeated, but don't ping.
    // A thread's request is only delayed, since the user may not have seen it.
    let silent = decided == Delivery::Drop || (question.is_none() && human_here && !fingerprint.starts_with("thread-"));
    let id = assistant.next_notice_id();
    assistant.notices.push(Notice {
        id, text, task_id, urgent, at: now, deliver_at,
        delivered_at: silent.then_some(now), seen_at: silent.then_some(now),
        question,
        fingerprint,
    });
    if assistant.notices.len() > MAX_NOTICES {
        let extra = assistant.notices.len() - MAX_NOTICES;
        assistant.notices.drain(..extra);
    }
    true
}

/// Mark due notices delivered. Several non-urgent ones become one digest
/// line in the conversation. Returns what to push to the phone.
pub fn deliver_due(assistant: &mut PersonalAssistant, now: u64) -> Vec<Notice> {
    let due: Vec<usize> = assistant.notices.iter().enumerate()
        .filter(|(_, n)| n.delivered_at.is_none() && n.deliver_at <= now)
        .map(|(i, _)| i).collect();
    if due.is_empty() {
        return vec![];
    }
    // A non-urgent notice that's due pulls the other pending ones forward,
    // unless quiet hours hold them.
    let (policy, quiet) = (interruptions::policy_of(assistant), Quiet::of(assistant));
    let mut out = Vec::new();
    for i in due {
        // Settings may have changed since it was queued, so ask again.
        let notice = &assistant.notices[i];
        let kind = interruptions::kind_of(assistant, &notice.fingerprint, notice.urgent);
        if !interruptions::speaks(policy.attention, kind) {
            assistant.notices[i].delivered_at = Some(now);
            assistant.notices[i].seen_at = Some(now);
            continue;
        }
        if let Some(end) = interruptions::held_until(&policy, &quiet, kind, notice.urgent, now) {
            assistant.notices[i].deliver_at = end;
            continue;
        }
        let notice = &mut assistant.notices[i];
        notice.delivered_at = Some(now);
        // The thread's own card is its notice in Deck; only the text is Alfred's.
        if notice.fingerprint.starts_with("thread-") {
            notice.seen_at = Some(now);
        }
        out.push(notice.clone());
    }
    // These already have their own line in the conversation.
    let said = |n: &Notice| ["watch", "job-", "remote-"].iter().any(|kind| n.fingerprint.starts_with(kind));
    let calm: Vec<&Notice> = out.iter().filter(|n| !n.urgent && !said(n)).collect();
    if calm.len() > 1 {
        let lines: Vec<String> = calm.iter().map(|n| format!("- {}", n.text)).collect();
        assistant.post("assistant", "notice", format!("While you were away:\n{}", lines.join("\n")), None, None, now);
    }
    out
}

/// The next time a held notice is due.
pub fn next_due(assistant: &PersonalAssistant) -> Option<u64> {
    assistant.notices.iter().filter(|n| n.delivered_at.is_none()).map(|n| n.deliver_at).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::QuietHours;

    pub(crate) fn blank() -> PersonalAssistant {
        serde_json::from_value(serde_json::json!({
            "id": "asst-1", "name": "A", "style": "", "hostId": "h", "profile": null, "allowedFolders": [],
            "paused": false, "revision": 1, "createdAt": 0, "counters": {"message":0,"event":0,"task":0,"decision":0},
            "messages": [], "events": [], "tasks": []
        })).unwrap()
    }

    #[test]
    fn the_same_result_is_announced_once() {
        let mut a = blank();
        assert!(notify(&mut a, "Disk 80%".into(), None, false, "result:pt-1:abc".into(), 1_000));
        assert!(!notify(&mut a, "Disk 80%".into(), None, false, "result:pt-1:abc".into(), 5_000));
        assert!(!notify(&mut a, "Disk at 80%".into(), None, false, "result:pt-1:abc".into(), 9_000));
        assert_eq!(a.notices.len(), 1);
    }

    #[test]
    fn quiet_hours_hold_a_notice_until_they_end() {
        let mut a = blank();
        a.quiet_hours = Some(QuietHours { start: "22:00".into(), end: "07:00".into() });
        let at_23 = 23 * 3_600_000;
        assert!(notify(&mut a, "Done".into(), None, true, "x".into(), at_23));
        assert_eq!(a.notices[0].deliver_at, 24 * 3_600_000 + 7 * 3_600_000);
        assert!(deliver_due(&mut a, at_23 + 60_000).is_empty());
        assert_eq!(deliver_due(&mut a, 31 * 3_600_000).len(), 1);
    }
}
