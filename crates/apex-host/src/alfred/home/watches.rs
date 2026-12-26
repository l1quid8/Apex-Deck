//! Watches and standing schedules: what to list, and turning one off or on.

use super::{clock, short, when, HomeWatch};
use crate::personal::{now, DecisionStatus, PersonalAssistant, Schedule, ScheduleStatus};
use crate::personal_responsibilities::{DecisionStatus as WatchDecision, ResponsibilityState};
use crate::personal_settings::Changed;

/// Where request ids already applied are kept, so a repeat changes nothing.
const REQUESTS: &str = "watchRequests";
const MAX_REQUESTS: usize = 100;

pub(super) fn watches(assistant: &PersonalAssistant, at: u64, title: impl Fn(&str) -> Option<String>) -> Vec<HomeWatch> {
    let watching = assistant.responsibilities.iter().filter_map(|watch| {
        let on = match watch.state {
            ResponsibilityState::Watching => true,
            // A paused watch past its deadline can't be turned on again.
            ResponsibilityState::Paused if watch.until_ms > at => false,
            _ => return None,
        };
        let until = format!("Until {}.", when(assistant, watch.until_ms, at));
        let waiting = watch.decision.as_ref().is_some_and(|d| d.status == WatchDecision::Pending);
        let note = if !on {
            format!("Paused. {until}")
        } else if waiting {
            format!("Waiting for your answer. {until}")
        } else if watch.risk_only {
            format!("{until} Only writes if something is blocked.")
        } else {
            format!("{until} Writes when there is news.")
        };
        Some(HomeWatch {
            id: watch.id.clone(),
            title: title(&watch.thread_id).map_or_else(|| short(&watch.objective, 80), |t| format!("Watch “{}”", short(&t, 60))),
            note,
            on,
            repeats: false,
            thread_id: Some(watch.thread_id.clone()),
        })
    });
    let standing = assistant.schedules.iter().filter_map(|schedule| {
        let superseded = schedule.decision.as_ref().is_some_and(|d| d.status == DecisionStatus::Superseded);
        let (on, note) = match schedule.status {
            ScheduleStatus::Active => (true, every(assistant, schedule, at)),
            ScheduleStatus::Proposed if schedule.paused => (false, format!("Paused. {}", every(assistant, schedule, at))),
            // Deck stopped it itself; an unconfirmed one is listed with what needs you.
            ScheduleStatus::Proposed if superseded => (false, "Paused because access changed. Ask for it again.".into()),
            _ => return None,
        };
        Some(HomeWatch { id: schedule.id.clone(), title: short(&schedule.goal, 80), note, on, repeats: true, thread_id: None })
    });
    watching.chain(standing).collect()
}

fn every(assistant: &PersonalAssistant, schedule: &Schedule, at: u64) -> String {
    if let Some(time) = schedule.daily_at.as_deref().and_then(super::brief::minutes) {
        return format!("Every day at {}.", clock(time));
    }
    let Some(ms) = schedule.every_ms else { return "Repeats.".into() };
    let minutes = ms / 60_000;
    let (count, unit) = match minutes {
        m if m % 1440 == 0 && m > 0 => (m / 1440, "day"),
        m if m % 60 == 0 && m > 0 => (m / 60, "hour"),
        m => (m, "minute"),
    };
    let gap = if count == 1 { format!("Every {unit}.") } else { format!("Every {count} {unit}s.") };
    match schedule.next_at.filter(|_| schedule.status == ScheduleStatus::Active) {
        Some(next) => format!("{gap} Next {}.", when(assistant, next, at)),
        None => gap,
    }
}

impl crate::Host {
    pub(super) fn watch_set(&self, assistant_id: &str, request_id: &str, watch_id: &str, on: bool) -> Result<Changed, String> {
        let request = request_id.trim();
        if request.is_empty() || request.len() > 128 {
            return Err("That request couldn't be read. Try again.".into());
        }
        self.change_assistant(assistant_id, |assistant| {
            if assistant.archived_at.is_some() {
                return Err(format!("{} is archived. Restore it first.", assistant.name));
            }
            let mut applied = assistant.extra.get(REQUESTS).and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
            let saved = serde_json::json!({"id": request, "watch": watch_id, "on": on});
            if let Some(earlier) = applied.iter().find(|row| row["id"] == request) {
                return if *earlier == saved { Ok(()) } else { Err("That request was already used for something else.".into()) };
            }
            if assistant.responsibilities.iter().any(|w| w.id == watch_id) {
                self.watch_turn(assistant, watch_id, on, now())?;
            } else {
                schedule_turn(assistant, watch_id, on, now())?;
            }
            applied.push(saved);
            let extra = applied.len().saturating_sub(MAX_REQUESTS);
            applied.drain(..extra);
            assistant.extra.insert(REQUESTS.into(), applied.into());
            Ok(())
        })?;
        Ok(Changed { assistant: self.personal_get(assistant_id)? })
    }

    fn watch_turn(&self, assistant: &mut PersonalAssistant, id: &str, on: bool, at: u64) -> Result<(), String> {
        let index = assistant.responsibilities.iter().position(|w| w.id == id).ok_or("That watch doesn't exist.")?;
        let watch = &assistant.responsibilities[index];
        if !watch.live() {
            return Err("That watch has ended.".into());
        }
        let next = if on { ResponsibilityState::Watching } else { ResponsibilityState::Paused };
        if watch.state == next {
            return Ok(());
        }
        if on {
            if watch.until_ms <= at {
                return Err("That watch has ended.".into());
            }
            if !self.responsibility_target_allowed(assistant, watch) {
                return Err("Access to that thread has changed, so the watch stays off.".into());
            }
        }
        assistant.responsibilities[index].state = next;
        Ok(())
    }
}

/// Turning one back on never runs what was missed, and every run is still
/// checked against its saved approval and today's access before it starts.
pub(super) fn schedule_turn(assistant: &mut PersonalAssistant, id: &str, on: bool, at: u64) -> Result<(), String> {
    let index = assistant.schedules.iter().position(|s| s.id == id).ok_or("That watch doesn't exist.")?;
    let schedule = assistant.schedules[index].clone();
    match (schedule.status, on) {
        (ScheduleStatus::Cancelled, _) => return Err("That schedule was cancelled.".into()),
        (ScheduleStatus::Active, true) => {}
        (ScheduleStatus::Active, false) => {
            let entry = &mut assistant.schedules[index];
            (entry.status, entry.paused, entry.next_at) = (ScheduleStatus::Proposed, true, None);
        }
        (ScheduleStatus::Proposed, on) => match schedule.decision.as_ref().map(|d| (d.status, d.params_hash == schedule.params_hash)) {
            Some((DecisionStatus::Open, _)) => return Err("Confirm it in the chat first.".into()),
            _ if !on => {}
            Some((DecisionStatus::Approved, true)) if schedule.paused => {
                let next = crate::personal_worker::next_fire(assistant, &Schedule { next_at: None, ..schedule.clone() }, at);
                let entry = &mut assistant.schedules[index];
                (entry.status, entry.paused, entry.next_at) = (ScheduleStatus::Active, false, next);
            }
            _ => return Err("Access changed since you approved it. Ask for it again.".into()),
        },
    }
    Ok(())
}
