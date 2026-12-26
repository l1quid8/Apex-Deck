//! Reports for a watch asked in everyday words. It only tells; it never sends.
use super::{next_seq, ReportKind, Responsibility, ResponsibilityState, WatchedWorker};
use crate::personal::{OutsideSource, PersonalAssistant};
use apex_core::RoomSnapshot;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What the person asked to hear about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchCondition {
    Blocked,
    Finished,
    Failed,
    Any,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlainWatch {
    pub condition: WatchCondition,
    /// Only this agent's replies and failures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default)]
    pub told_waiting: bool,
    /// Failures up to this time are old or already told.
    pub failed_after: u64,
    /// Agents whose newest reply hasn't been told yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreported: Vec<String>,
}

/// What Deck observes about the thread right now.
#[derive(Default)]
pub(super) struct Live {
    pub busy: bool,
    pub waiting: bool,
    /// When a reply last failed, and which agent's.
    pub failure: Option<(u64, String)>,
}

const SOON_MS: u64 = 5_000;

/// The agent's own words say there is more to come, so going quiet isn't the end.
fn unfinished(said: &str) -> bool {
    let said = said.to_lowercase().replace('’', "'");
    [
        "still working", "still running", "still in progress", "in progress", "working on it", "not finished", "isn't finished",
        "haven't finished", "hasn't finished", "not done", "isn't done", "not ready", "isn't ready", "not complete", "almost done",
        "almost finished", "nearly done", "nearly finished", "will continue", "i'll continue", "i'll keep going",
    ]
    .iter()
    .any(|words| said.contains(words))
}

impl Responsibility {
    /// Returns how soon to look again when a reply is waiting for the thread to go quiet.
    pub(super) fn report_condition(
        &mut self,
        a: &mut PersonalAssistant,
        title: &str,
        snapshot: &RoomSnapshot,
        live: Live,
        at: u64,
    ) -> Option<u64> {
        let mut plain = self.plain.take()?;
        for p in &snapshot.participants {
            self.workers
                .entry(p.id.to_string())
                .or_insert_with(|| WatchedWorker {
                    name: p.display_name.clone(),
                    report: None,
                    open_risks: Vec::new(),
                });
        }
        let had_risks = self.workers.values().any(|w| !w.open_risks.is_empty());
        for id in self.collect_reports(snapshot, at) {
            if plain.agent.as_ref().is_none_or(|agent| agent == &id) && !plain.unreported.contains(&id) {
                plain.unreported.push(id);
            }
        }
        let failed = live
            .failure
            .filter(|(when, id)| *when > plain.failed_after && plain.agent.as_ref().is_none_or(|agent| agent == id))
            .map(|(when, id)| {
                plain.failed_after = when;
                self.workers.get(&id).map_or(id.clone(), |w| w.name.clone())
            });
        let newly_waiting = live.waiting && !plain.told_waiting;
        plain.told_waiting = live.waiting;
        let waiting = format!("{title} is waiting for you.");
        // (words, whether they quote an agent)
        let mut lines: Vec<(String, bool)> = Vec::new();
        let mut done = false;
        let said = |workers: &std::collections::BTreeMap<String, WatchedWorker>, id: &String| {
            let worker = workers.get(id)?;
            let report = worker.report.as_ref()?;
            Some((worker.name.clone(), report.excerpt.clone(), report.kind))
        };
        match plain.condition {
            WatchCondition::Blocked => {
                if newly_waiting {
                    lines.push((waiting, false));
                }
                if let Some(name) = failed {
                    lines.push((format!("{title} is stuck: {name}'s reply failed."), false));
                }
                for worker in self.workers.iter_mut().filter(|(id, _)| plain.agent.as_ref().is_none_or(|a| a == *id)).map(|(_, w)| w) {
                    for risk in worker.open_risks.iter_mut().filter(|r| !r.question_posted) {
                        risk.question_posted = true;
                        lines.push((format!("{title} may be blocked. {} reported “{}”", worker.name, risk.excerpt), true));
                    }
                }
                if had_risks && self.workers.values().all(|w| w.open_risks.is_empty()) {
                    lines.push((format!("{title} is no longer blocked."), true));
                }
                plain.unreported.clear();
            }
            WatchCondition::Finished => {
                if newly_waiting {
                    lines.push((format!("{waiting} It isn't finished yet."), false));
                }
                if let Some(name) = failed {
                    plain.unreported.clear();
                    lines.push((format!("{name}'s reply in {title} failed, so it isn't finished."), false));
                } else if !live.busy && !live.waiting {
                    let last = plain.unreported.last().and_then(|id| said(&self.workers, id));
                    let more = last.as_ref().is_some_and(|(_, excerpt, kind)| *kind != ReportKind::Risk && unfinished(excerpt));
                    if let (true, Some((name, excerpt, _))) = (more, &last) {
                        lines.push((format!("{title} went quiet, but it isn't finished. {name} said “{excerpt}” I'm still watching it."), true));
                        plain.unreported.clear();
                    } else if let Some((name, excerpt, kind)) = last {
                        lines.push((
                            if kind == ReportKind::Risk {
                                format!("{title} stopped, and {name} reported a problem: “{excerpt}”")
                            } else {
                                format!("{title} is finished. {name} said “{excerpt}”")
                            },
                            true,
                        ));
                        done = true;
                    }
                }
            }
            WatchCondition::Failed => {
                if let Some(name) = failed {
                    lines.push((format!("{name}'s reply in {title} failed."), false));
                    done = true;
                } else if let Some((name, excerpt)) = plain.unreported.iter().find_map(|id| {
                    said(&self.workers, id)
                        .filter(|(_, excerpt, kind)| *kind == ReportKind::Risk && excerpt.to_lowercase().contains("fail"))
                        .map(|(name, excerpt, _)| (name, excerpt))
                }) {
                    lines.push((format!("Something failed in {title}. {name} reported “{excerpt}”"), true));
                    done = true;
                }
                plain.unreported.clear();
            }
            WatchCondition::Any => {
                if newly_waiting {
                    lines.push((waiting, false));
                }
                if let Some(name) = failed {
                    lines.push((format!("{name}'s reply in {title} failed."), false));
                }
                if !live.busy || live.waiting {
                    for (name, excerpt, _) in plain.unreported.iter().filter_map(|id| said(&self.workers, id)) {
                        lines.push((format!("{title}: {name} reported “{excerpt}”"), true));
                    }
                    plain.unreported.clear();
                }
            }
        }
        for (text, quotes) in lines {
            if quotes {
                a.post_outside(OutsideSource::Report, text, Some(self.source_event_id.clone()), at);
            } else {
                a.post("assistant", "update", text, None, Some(self.source_event_id.clone()), at);
            }
        }
        if done {
            self.state = ResponsibilityState::Finished;
        }
        let soon = (!done && live.busy && !plain.unreported.is_empty()).then(|| at.saturating_add(SOON_MS));
        self.plain = Some(plain);
        self.next_origin_seq = self.next_origin_seq.max(next_seq(snapshot));
        soon
    }

    /// The last word on a plain watch whose time ran out.
    pub(super) fn expire(&mut self, a: &mut PersonalAssistant, title: &str, at: u64) {
        let unseen = match self.plain.as_ref().map(|p| p.condition) {
            Some(WatchCondition::Finished) => " I didn't see it finish.",
            _ => "",
        };
        self.state = ResponsibilityState::Finished;
        a.post(
            "assistant",
            "update",
            format!("I stopped watching {title}.{unseen}"),
            None,
            Some(self.source_event_id.clone()),
            at,
        );
    }
}
