//! Conversational handoff: the human's words decide who works and where.
//!
//! One `PendingHandoff` carries a job until it starts. Each turn fills what
//! the human said, then `settle` either starts it, asks one question in words,
//! or (when the human must confirm) shows a host-written plan with Start.
//! Model text never fills a slot once Alfred has read outside content, and the
//! plan is always written here from saved ids and names, never by the model.

use super::intent::{self, Named, ThreadPick, ThreadTarget};
use super::language::{self, Target};
mod refine;
mod initial;
pub(crate) use initial::InitialHandoff;
mod start;
#[cfg(test)]
pub(super) use start::ConsumeChatHandoff;
use super::{
    ClarificationThread, HandoffClarification, HandoffConstraints, HandoffSlot, PendingHandoff,
};
use crate::assistant_tasks::{TaskDestination, TaskMode};
use crate::personal::{EventSource, PersonalAssistant};
use crate::personal_workspace::ProjectRef;

/// What Alfred proposed, used only when no outside text was in his context.
pub(crate) struct Proposal {
    pub destination: Option<TaskDestination>,
    pub brief: String,
    pub mode: TaskMode,
}

pub(crate) enum HandoffResolution {
    /// Admit now through ordinary delegation admission.
    Start { project: ProjectRef, destination: TaskDestination, brief: String, mode: TaskMode, sentence: String },
    Reply(String),
    Refuse(String),
}

/// What `settle` decided for a draft.
enum Settled {
    Start(PendingHandoff),
    Wait(PendingHandoff, String),
    Refuse(String),
}

/// Everything the host knows about the choices, with current names.
struct Choices {
    projects: Vec<(ProjectRef, String)>,
    /// Assigned projects currently switched off (`ProjectTools::Off`). Never
    /// offered as selectable targets; used only so naming a disabled project
    /// explains why it isn't available instead of ignoring or rerouting it.
    disabled_projects: Vec<(ProjectRef, String)>,
    /// (project, thread id, title, participant ids)
    threads: Vec<(ProjectRef, String, String, Vec<String>)>,
    /// Eligible room participant configs keyed by thread id.
    thread_profiles: Vec<(String, Vec<apex_core::ParticipantConfig>)>,
    /// Saved agents a personal job may use: id, current name, profile.
    agents: Vec<apex_core::ParticipantConfig>,
    /// Room participant names for ids that aren't saved agents.
    room_names: Vec<(String, String)>,
    /// A saved thread couldn't be verified, so it isn't in `threads`.
    skipped_thread: bool,
}

impl Choices {
    /// No thread is listed for `project`, but one that was left out may be in it.
    fn may_hide_thread(&self, project: Option<&ProjectRef>) -> bool {
        self.skipped_thread && self.threads_in(project).is_empty()
    }

    fn ask_where(&self, project: &ProjectRef) -> String {
        format!("Where should this go in {}? I can't open one of your saved threads, so I can't add it there. Say \"new thread\" to start one.", self.project_label(project))
    }

    fn name(&self, id: &str) -> String {
        self.agents.iter().find(|p| p.id.as_str() == id).map(|p| p.display_name.clone())
            .or_else(|| self.room_names.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()))
            .unwrap_or_else(|| id.to_owned())
    }

    fn project_label(&self, project: &ProjectRef) -> String {
        self.projects.iter().find(|(p, _)| p == project).map(|(_, l)| l.clone()).unwrap_or_else(|| project.cwd.clone())
    }

    fn project_names(&self) -> Vec<Named> {
        let mut out = Vec::new();
        for (project, label) in &self.projects {
            out.push(Named { id: project.workspace_id.clone(), name: label.clone() });
            let folder = std::path::Path::new(&project.cwd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !folder.is_empty() && !folder.eq_ignore_ascii_case(label) {
                out.push(Named { id: project.workspace_id.clone(), name: folder });
            }
        }
        out
    }

    fn disabled_project_label(&self, project: &ProjectRef) -> String {
        self.disabled_projects
            .iter()
            .find(|(p, _)| p == project)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| project.cwd.clone())
    }

    fn disabled_project_names(&self) -> Vec<Named> {
        let mut out = Vec::new();
        for (project, label) in &self.disabled_projects {
            out.push(Named { id: project.workspace_id.clone(), name: label.clone() });
            let folder = std::path::Path::new(&project.cwd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !folder.is_empty() && !folder.eq_ignore_ascii_case(label) {
                out.push(Named { id: project.workspace_id.clone(), name: folder });
            }
        }
        out
    }


    fn threads_in(&self, project: Option<&ProjectRef>) -> Vec<Named> {
        self.threads.iter().filter(|(p, ..)| project.is_none_or(|want| want == p))
            .map(|(_, id, title, _)| Named { id: id.clone(), name: title.clone() }).collect()
    }

    fn thread(&self, id: &str) -> Option<&(ProjectRef, String, String, Vec<String>)> {
        self.threads.iter().find(|(_, thread, ..)| thread == id)
    }

    /// Agents the human could name: saved agents by current name, then any
    /// room participant that isn't a saved agent.
    fn agent_names(&self) -> Vec<Named> {
        let mut out = self.agents.iter().map(|p| Named { id: p.id.to_string(), name: p.display_name.clone() }).collect::<Vec<_>>();
        for (id, name) in &self.room_names {
            if !out.iter().any(|n| n.id == *id) {
                out.push(Named { id: id.clone(), name: name.clone() });
            }
        }
        out
    }

    fn profile(&self, id: &str) -> Option<&apex_core::ParticipantConfig> {
        self.agents.iter().find(|p| p.id.as_str() == id)
    }

    /// `offered` was a plan with agents who can work in a separate copy, and
    /// the person's answer put agents who can't on the job instead. That
    /// turns the offer down: the offered agents stay off this request until
    /// the person names them. Saved with the request's other exclusions, so
    /// settling, model updates and the final dispatch check all honour it.
    fn note_declined_swap(&self, offered: &PendingHandoff, next: &mut PendingHandoff) {
        let capable = |id: &String| self.profile(id).is_some_and(crate::assistant_isolation::isolated_capable);
        let (Some(was), Some(now)) = (offered.destination.as_ref(), next.destination.as_ref()) else { return };
        if !offered.ready_for_consent() || offered.mode != TaskMode::Isolated || now.workers.is_empty() || now.workers.iter().any(capable) {
            return;
        }
        let declined = was.workers.iter().filter(|id| !now.workers.contains(id) && capable(id)).cloned().collect::<Vec<_>>();
        next.constraints.merge_exclusions(&[], false, &declined, &[], false);
    }

    /// Agents the reply says to keep ("no, keep Negron", "stick with Negron").
    /// The leading "no" turns down the plan on the table, not the agent
    /// named after "keep", so these count as chosen and never as rejected.
    fn kept_agents(&self, text: &str) -> Vec<String> {
        let norm = text.to_lowercase().replace('’', "'");
        let wanted = Self::after_leading_no(&norm);
        let named = self.agent_names();
        let turned_down = wanted
            .as_ref()
            .map(|(rest, _)| intent::negated_workers(rest, &named))
            .unwrap_or_default();
        self.agents
            .iter()
            .zip(&named)
            .filter(|(p, name)| {
                refine::clause_keeps(&norm, &[p.display_name.to_lowercase().as_str()])
                    || wanted.as_ref().is_some_and(|(rest, words)| {
                        !turned_down.contains(&name.id)
                            && intent::mentions_worker(rest, std::slice::from_ref(*name))
                            && Self::after_no_words_only_name_choice(
                                words,
                                name,
                                &named,
                                &turned_down,
                            )
                    })
            })
            .map(|(p, _)| p.id.to_string())
            .collect()
    }

    /// What follows a leading "no" that turns down the plan on the table
    /// ("no, Negron", "nah — Negron.", "no thanks, I want Negron"), when the
    /// rest is only a short statement of who the person wants. "No Opussy"
    /// has no break after the "no": there it negates the name, as before.
    fn after_leading_no(norm: &str) -> Option<(&str, Vec<&str>)> {
        const FILLER: &[&str] = &["actually", "wait", "hmm", "um", "uh", "oh", "well"];
        if norm.contains('?') {
            return None;
        }
        let breaks = |c: char| !c.is_alphanumeric() && c != '\'';
        let mut rest = norm.trim_start_matches(breaks);
        while let Some(after) = FILLER.iter().find_map(|word| rest.strip_prefix(word).filter(|after| after.starts_with(breaks))) {
            rest = after.trim_start_matches(breaks);
        }
        let (cue, after) = ["no thank you", "no thanks", "nope", "nah", "no"].iter().find_map(|cue| rest.strip_prefix(cue).map(|after| (*cue, after)))?;
        if !after.starts_with(breaks) || (cue == "no" && !after.trim_start().starts_with(|c: char| breaks(c) && !c.is_whitespace())) {
            return None;
        }
        let rest = after.trim_start_matches(breaks);
        let words = rest.split(breaks).filter(|word| !word.is_empty()).collect::<Vec<_>>();
        (!words.is_empty() && words.len() <= 6).then_some((rest, words))
    }

    /// Every word after a leading "no" must be a short preference word, the
    /// chosen agent's own name/id words, or a negated other agent ("no, not
    /// Opussy, Negron"). That keeps namesake threads ("no, the Methos thread.")
    /// and short complaints ("no, Negron failed.") from being treated as
    /// picking that agent.
    fn after_no_words_only_name_choice(
        words: &[&str],
        chosen: &Named,
        all_agents: &[Named],
        turned_down: &[String],
    ) -> bool {
        const WANT: &[&str] = &[
            "i", "i'd", "want", "wanted", "said", "meant", "mean", "like", "prefer",
            "would", "rather", "just", "only", "still", "please", "it's", "use",
            "the", "agent", "for", "me", "though",
        ];
        const TURN_DOWN: &[&str] = &[
            "not", "no", "never", "without", "except", "dont", "don't", "skip", "avoid",
        ];
        let breaks = |c: char| !c.is_alphanumeric() && c != '\'';
        let tokens_of = |agent: &Named| -> Vec<String> {
            let mut out = Vec::new();
            for raw in [agent.name.as_str(), agent.id.as_str()] {
                let lower = raw.to_lowercase().replace('’', "'");
                for w in lower.split(breaks).filter(|w| !w.is_empty()) {
                    if !out.iter().any(|existing| existing == w) {
                        out.push(w.to_owned());
                    }
                }
            }
            out
        };
        let chosen_tokens = tokens_of(chosen);
        let declined_tokens: Vec<String> = all_agents
            .iter()
            .filter(|a| turned_down.contains(&a.id))
            .flat_map(tokens_of)
            .collect();
        words.iter().all(|w| {
            WANT.contains(w)
                || chosen_tokens.iter().any(|t| t == w)
                || (!turned_down.is_empty()
                    && (TURN_DOWN.contains(w) || declined_tokens.iter().any(|t| t == w)))
        })
    }

    fn separate_copy_capable(
        &self,
        project: Option<&ProjectRef>,
        thread_id: Option<&str>,
        worker_id: &str,
    ) -> bool {
        if let Some(room_id) = thread_id {
            if let Some(profile) = self
                .thread_profiles
                .iter()
                .find(|(id, _)| id == room_id)
                .and_then(|(_, participants)| {
                    participants.iter().find(|p| p.id.as_str() == worker_id)
                })
            {
                return crate::assistant_isolation::isolated_capable(profile);
            }
        }
        if let Some(profile) = self.profile(worker_id) {
            return crate::assistant_isolation::isolated_capable(profile);
        }
        let mut matched = self
            .threads
            .iter()
            .filter(|(p, ..)| project.is_none_or(|want| want == p))
            .filter_map(|(_, room_id, ..)| {
                self.thread_profiles
                    .iter()
                    .find(|(id, _)| id == room_id)
                    .and_then(|(_, participants)| {
                        participants.iter().find(|p| p.id.as_str() == worker_id)
                    })
            })
            .peekable();
        matched.peek().is_some()
            && matched.all(crate::assistant_isolation::isolated_capable)
    }
}

fn join_names(names: &[String], last: &str) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., end] => format!("{} {last} {end}", rest.join(", ")),
    }
}

impl crate::Host {
    fn handoff_choices(&self, assistant: &PersonalAssistant) -> Result<Choices, String> {
        let projects = assistant.projects.iter().filter(|b| self.checked_handoff_project(assistant, &b.project).is_ok())
            .map(|b| (b.project.clone(), self.delegation_project(&b.project))).collect::<Vec<_>>();
        let disabled_projects = assistant
            .projects
            .iter()
            .filter(|b| b.tools == crate::personal_workspace::ProjectTools::Off)
            .map(|b| (b.project.clone(), self.delegation_project(&b.project)))
            .collect::<Vec<_>>();
        let (rooms, skipped_thread) = self.personal_handoff_rooms(assistant)?;
        let mut room_names = Vec::new();
        let mut threads = Vec::new();
        let mut thread_profiles = Vec::new();
        for (room, profiles) in rooms {
            for (id, name) in &room.workers {
                if !room_names.iter().any(|(i, _): &(String, String)| i == id) {
                    room_names.push((id.clone(), name.clone()));
                }
            }
            threads.push((room.project.clone(), room.thread.clone(), room.title.clone(), room.workers.iter().map(|(id, _)| id.clone()).collect()));
            thread_profiles.push((room.thread, profiles));
        }
        let agents = self.saved_handoff_profiles()?.into_iter()
            .filter(|p| crate::personal_worker::endpoint_refusal(assistant, p).is_none()).collect();
        Ok(Choices { projects, disabled_projects, threads, thread_profiles, agents, room_names, skipped_thread })
    }

    /// The verified human text behind `event_id`, or why it can't start work.
    pub(super) fn handoff_human_text(assistant: &PersonalAssistant, event_id: &str) -> Result<(String, Option<String>), String> {
        let event = assistant.events.iter().find(|e| e.id == event_id).ok_or("Your message is no longer available.")?;
        let EventSource::Human { text, view_context } = &event.source else { return Err("Only your own message can start work.".into()) };
        if text.len() > 16_000 || !assistant.messages.iter().any(|m| m.role == "human" && m.event_id.as_deref() == Some(event_id)
            && m.text == *text && m.legacy.is_none() && m.outside.is_none()) {
            return Err("Only your own message can start work.".into());
        }
        let focused = view_context.as_ref().filter(|v| v.host_id == assistant.host_id).and_then(|v| v.focused_thread_id.clone());
        Ok((text.clone(), focused))
    }

    /// Turn the human's message (and Alfred's proposal, when clean) into a
    /// start, one question, or a plan to confirm. Saves the draft it needs.
    pub(crate) fn resolve_personal_handoff(&self, assistant: &PersonalAssistant, event_id: &str, proposal: Option<Proposal>, seen_outside: bool) -> Result<HandoffResolution, String> {
        self.resolve_handoff(assistant, event_id, proposal, seen_outside, false, None)
    }

    /// Alfred answered in words, but your message clearly asked for a job: it
    /// names an agent or asks for a new thread. Keep the half-set-up job so
    /// your next reply ("call it bug #4", "apex-deck") can finish it. Alfred
    /// never proposed it, so it always waits for Start. Returns the one
    /// question (or plan) to show instead of Alfred's reply, or None to keep
    /// his reply.
    pub(crate) fn hold_unproposed_handoff(&self, assistant: &PersonalAssistant, event_id: &str, seen_outside: bool) -> Result<Option<String>, String> {
        let Ok((text, _)) = Self::handoff_human_text(assistant, event_id) else { return Ok(None) };
        let text = language::authored_words(&text);
        if intent::clearly_not_work(text) { return Ok(None); }
        let choices = self.handoff_choices(assistant)?;
        let names_agent = !intent::named_workers(&language::routing_words(text), &choices.agent_names(), false).is_empty();
        let new_thread = matches!(intent::thread_pick(&text, &[]), Some(ThreadPick::New { .. }));
        let disabled_names = choices.disabled_project_names();
        let names_disabled_project = !disabled_names.is_empty() && {
            let mut known = choices.project_names();
            known.extend(disabled_names.iter().cloned());
            let project_route = intent::strip_title_spans(text, &known);
            matches!(
                language::project(&project_route, &choices.disabled_projects, &disabled_names, false),
                Target::Assigned(_)
            )
        };
        if !(names_agent && new_thread)
            && (!intent::requests_work(text) || (!names_agent && !new_thread && !names_disabled_project))
        {
            return Ok(None);
        }
        match self.resolve_handoff(assistant, event_id, None, seen_outside, true, None)? {
            HandoffResolution::Reply(reply) => {
                let held = self.personal_get(&assistant.id)?.pending_handoffs.iter().any(|d| d.source_event_id == event_id);
                Ok(held.then_some(reply))
            }
            HandoffResolution::Refuse(_) => Ok(None),
            // Unreachable: a held job always waits for Start.
            HandoffResolution::Start { .. } => Ok(None),
        }
    }

    fn resolve_handoff(&self, assistant: &PersonalAssistant, event_id: &str, proposal: Option<Proposal>, seen_outside: bool, hold: bool, interpretation: Option<initial::Interpretation>) -> Result<HandoffResolution, String> {
        let (text, focused) = match Self::handoff_human_text(assistant, event_id) {
            Ok(found) => found,
            Err(why) => return Ok(HandoffResolution::Refuse(format!("I didn't start anything. {why}"))),
        };
        if assistant.paused || assistant.archived_at.is_some() {
            return Ok(HandoffResolution::Refuse("I didn't start anything: I'm paused.".into()));
        }
        let authored = language::authored_words(&text);
        let route = language::routing_words(authored);
        let seen_outside = seen_outside || authored != text.trim();
        let work = intent::requests_work(&route);
        // No verified plan consumed this answer. A fresh model proposal
        // cannot turn a bare yes into another request to confirm itself.
        if assistant.pending_handoffs.is_empty() && intent::confirms(authored) {
            return Ok(HandoffResolution::Refuse("I don’t have a handoff plan to confirm. What should the agent work on?".into()));
        }
        if interpretation.is_none() && intent::refers_to_task(&route) {
            return Ok(HandoffResolution::Refuse("I couldn’t verify the earlier request. What should the agent work on?".into()));
        }
        if !work && interpretation.is_none() && (!hold && proposal.is_none() || intent::clearly_not_work(authored)) {
            return Ok(HandoffResolution::Refuse("I haven’t started any work. Did you want me to hand this off or just talk it through?".into()));
        }
        // Alfred's own fields count only with no outside text in context, and
        // a request that wasn't clearly for work always waits for Start.
        let clean = proposal.filter(|_| !seen_outside);
        let mut confirm_required = seen_outside || !work || hold || interpretation.is_some();
        let choices = self.handoff_choices(assistant)?;

        let all_thread_intent = intent::thread_intent(authored, &choices.threads_in(None));
        let named_thread = all_thread_intent.target;
        let all_project_names = choices.project_names();
        let disabled_project_names = choices.disabled_project_names();
        let mut all_known_project_names = all_project_names.clone();
        all_known_project_names.extend(disabled_project_names.iter().cloned());
        let project_route = intent::strip_title_spans(authored, &all_known_project_names);
        let excluded_projects = intent::negated_projects(&project_route, &all_project_names);
        let excluded_disabled_projects =
            intent::negated_projects(&project_route, &disabled_project_names);
        let excluded_workers = intent::negated_workers(&route, &choices.agent_names());
        if seen_outside && interpretation.is_none() && !work && named_thread == ThreadTarget::Absent && intent::named_workers(&route, &choices.agent_names(), false).is_empty() {
            return Ok(HandoffResolution::Refuse("I haven’t started anything. What should the agent work on?".into()));
        }
        let target = language::project(&project_route, &choices.projects, &all_project_names, false);
        let disabled_named = if matches!(target, Target::Absent) && !disabled_project_names.is_empty() {
            match language::project(
                &project_route,
                &choices.disabled_projects,
                &disabled_project_names,
                false,
            ) {
                Target::Assigned(p) if !excluded_disabled_projects.contains(&p.workspace_id) => Some(p),
                _ => None,
            }
        } else {
            None
        };
        if disabled_named.is_some() {
            confirm_required = true;
        }
        let mut project = match &target {
            Target::Assigned(project) => Some(project.clone()),
            Target::Unclear => None,
            Target::Absent if disabled_named.is_some() => None,
            Target::Absent => (match &named_thread { ThreadTarget::Picked(ThreadPick::Existing(id)) => choices.thread(id).map(|t| t.0.clone()), _ => None })
                .or_else(|| focused.as_deref().and_then(|id| choices.thread(id)).map(|t| t.0.clone()))
                .or_else(|| (choices.projects.len() == 1).then(|| choices.projects[0].0.clone())),
        };
        if project.as_ref().is_some_and(|p| {
            excluded_projects.contains(&p.workspace_id)
                || self.checked_handoff_project(assistant, p).is_err()
        }) {
            project = None;
        }

        let project_names = project.as_ref()
            .map(|p| all_project_names.iter().filter(|n| n.id == p.workspace_id).cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let threads = choices.threads_in(project.as_ref());
        let project_thread_intent = intent::thread_intent(authored, &threads);
        let mut excluded_threads = all_thread_intent.excluded_threads;
        for id in project_thread_intent.excluded_threads {
            if !excluded_threads.contains(&id) {
                excluded_threads.push(id);
            }
        }
        let excluded_new_thread =
            all_thread_intent.excluded_new_thread || project_thread_intent.excluded_new_thread;
        let model_title = clean.as_ref().and_then(|p| p.destination.as_ref()).and_then(|d| d.new_thread_title.clone()).filter(|t| !t.trim().is_empty());
        // No typed title, no "on X" and no clean model title: Alfred asks for one.
        let title = || intent::new_title_in(authored, &project_names).or_else(|| intent::topic_title(authored)).or_else(|| model_title.clone());
        let mut unresolved_thread = false;
        let mut destination = match (project_thread_intent.target, named_thread) {
            (ThreadTarget::Picked(ThreadPick::Existing(id)), _)
            | (_, ThreadTarget::Picked(ThreadPick::Existing(id)))
                if !excluded_threads.contains(&id)
                    && choices.thread(&id).is_some_and(|t| project.as_ref() == Some(&t.0)) =>
            {
                Some(TaskDestination { thread_id: Some(id), workers: vec![], new_thread: false, new_thread_title: None })
            }
            (ThreadTarget::Picked(ThreadPick::New { .. }), _)
            | (_, ThreadTarget::Picked(ThreadPick::New { .. }))
                if !excluded_new_thread =>
            {
                Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: title() })
            }
            // Explicit destination could not be resolved (unknown, ambiguous, conflicting
            // with an exclusion, or in another project): ask instead of silently falling
            // back to a model suggestion or auto-creating a new thread.
            (ThreadTarget::Unresolved, _)
            | (_, ThreadTarget::Unresolved)
            | (ThreadTarget::Picked(_), _)
            | (_, ThreadTarget::Picked(_)) => {
                unresolved_thread = true;
                confirm_required = true;
                None
            }
            // With no outside text in context and no destination named by the human,
            // Alfred's own thread choice stands only when consistent with all human
            // exclusions, and unless he may want a new one only because he can't see
            // the old one. When a thread was left out, you confirm.
            (ThreadTarget::Absent, ThreadTarget::Absent) => {
                let model_dest = clean.as_ref().and_then(|p| p.destination.clone());
                let excluded_by_human = model_dest.as_ref().is_some_and(|d| {
                    (d.new_thread && excluded_new_thread)
                        || d.thread_id
                            .as_ref()
                            .is_some_and(|id| excluded_threads.contains(id))
                });
                if excluded_by_human {
                    confirm_required = true;
                    None
                } else {
                    model_dest
                        .filter(|d| {
                            (d.new_thread && !choices.may_hide_thread(project.as_ref()))
                                || d.thread_id
                                    .as_ref()
                                    .is_some_and(|id| threads.iter().any(|t| t.id == *id))
                        })
                        .map(|mut d| {
                            if d.new_thread
                                && d.new_thread_title
                                    .as_deref()
                                    .is_none_or(|t| t.trim().is_empty())
                            {
                                d.new_thread_title = title();
                            }
                            confirm_required |= choices.skipped_thread;
                            d
                        })
                }
            }
        };
        // A project with no threads yet can only take a new one unless the human
        // explicitly named a missing conversation or excluded starting a new thread.
        if destination.is_none()
            && !unresolved_thread
            && !excluded_new_thread
            && project.is_some()
            && threads.is_empty()
            && !choices.skipped_thread
        {
            destination = Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: title() });
        }

        // A complete model destination is still only a suggestion. Never carry
        // its roster into the draft unless the person chose those agents.
        let mut workers = intent::named_workers(&route, &choices.agent_names(), false);
        if workers.is_empty() {
            if let Some(suggested) = clean.as_ref().and_then(|p| p.destination.as_ref()) {
                if choices.matches_dictated_assignment(&route, &suggested.workers)
                    && !suggested.workers.iter().any(|id| excluded_workers.contains(id))
                {
                    workers = suggested.workers.clone();
                    confirm_required = true;
                }
            }
        }
        // Agents named before a thread is chosen ride along on a placeholder.
        match destination.as_mut() {
            Some(destination) => destination.workers = workers,
            None if !workers.is_empty() => destination = Some(TaskDestination { thread_id: None, workers, new_thread: false, new_thread_title: None }),
            None => {}
        }

        let proposed_mode = clean.as_ref().map(|p| p.mode).filter(|m| matches!(m, TaskMode::Isolated | TaskMode::ReadOnly)).unwrap_or(TaskMode::Isolated);
        let mode = if assistant.workspace_config_version.is_some() && assistant.profile.as_ref().is_some_and(|p| p.access == apex_core::Access::Read) {
            TaskMode::ReadOnly
        } else {
            crate::assistant_delegation::human_handoff_mode(&route, proposed_mode)
        };
        let brief = clean.as_ref().map(|p| p.brief.trim().to_owned()).filter(|b| !b.is_empty() && b.len() <= 16_000).unwrap_or_else(|| text.clone());
        let at = crate::personal::now();
        let avoid_separate_copy = refine::human_avoided_separate_copy(authored);
        if avoid_separate_copy && mode == TaskMode::Isolated {
            confirm_required = true;
        }
        let mut constraints = HandoffConstraints::default();
        constraints.merge_exclusions(
            &excluded_threads,
            excluded_new_thread,
            &excluded_workers,
            &excluded_projects,
            avoid_separate_copy,
        );
        let draft = PendingHandoff {
            id: format!("handoff-{event_id}"), revision: 1, source_event_id: event_id.into(), reference_event_id: None, original_request: text.clone(),
            brief, mode, project, destination, missing: HandoffSlot::Project, plan: None, clarification: None, constraints, confirm_required,
            selection_event_ids: vec![], assistant_id: assistant.id.clone(), host_id: assistant.host_id.clone(),
            created_at_ms: at, updated_at_ms: at,
        };
        let interpreted=interpretation.is_some();
        let exclusions = initial::HumanExclusions {
            threads: &excluded_threads,
            new_thread: excluded_new_thread,
            workers: &excluded_workers,
            projects: &excluded_projects,
            unresolved_thread,
        };
        let draft=if let Some(hint)=interpretation {
            let Some(draft)=hint.apply(&choices,draft,&target,&exclusions) else {
                return Ok(HandoffResolution::Refuse("I haven’t started anything. Which conversation and agent did you mean?".into()));
            };
            draft
        } else { draft };
        let settled = if let Some(disabled_proj) = disabled_named.as_ref().filter(|_| draft.project.is_none()) {
            let mut waiting = draft;
            let disabled_label = choices.disabled_project_label(disabled_proj);
            let other_labels = choices
                .projects
                .iter()
                .filter(|(p, _)| !waiting.constraints.excluded_projects.contains(&p.workspace_id))
                .map(|(_, l)| l.clone())
                .take(4)
                .collect::<Vec<_>>();
            waiting.missing = HandoffSlot::Project;
            waiting.confirm_required = true;
            waiting.plan = None;
            waiting.clarification = None;
            let ask = if other_labels.is_empty() {
                format!(
                    "I haven’t started anything: {disabled_label} is switched off in my settings. Turn {disabled_label} on in Settings and let me know, or tell me to drop this request."
                )
            } else {
                format!(
                    "I haven’t started anything: {disabled_label} is switched off in my settings. Turn it on in Settings, or pick another project: {}?",
                    join_names(&other_labels, "or")
                )
            };
            Settled::Wait(waiting, ask)
        } else if draft.mode == TaskMode::Isolated
            && draft.constraints.avoid_separate_copy
            && draft.project.is_some()
            && draft.destination.as_ref().is_some_and(|d| {
                (d.thread_id.is_some()
                    || (d.new_thread
                        && d.new_thread_title
                            .as_deref()
                            .is_some_and(|t| !t.trim().is_empty())))
                    && !d.workers.is_empty()
            })
        {
            let mut waiting = draft;
            waiting.confirm_required = true;
            waiting.missing = HandoffSlot::Confirm;
            waiting.plan = None;
            waiting.clarification = Some(Box::new(HandoffClarification {
                mode: Some(TaskMode::ReadOnly),
                choose_mode: true,
                ..Default::default()
            }));
            Settled::Wait(waiting, refine::ASK_MODE_CHOICE.into())
        } else if (unresolved_thread || excluded_new_thread)
            && draft.project.is_some()
            && draft.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none())
            && threads.is_empty()
        {
            let mut waiting = draft;
            let label = choices.project_label(waiting.project.as_ref().expect("checked project"));
            waiting.missing = HandoffSlot::Thread;
            waiting.confirm_required = true;
            let ask = if unresolved_thread {
                format!("I can’t find that conversation in {label}. Which thread should I use? You can say “new thread”.")
            } else {
                format!("There aren’t any existing conversations in {label} yet. Should I start a new thread?")
            };
            Settled::Wait(waiting, ask)
        } else {
            self.settle_handoff(assistant, &choices, draft)
        };
        match settled {
            Settled::Start(draft) => {
                let sentence = Self::handoff_plan(&choices, &draft, true);
                Ok(HandoffResolution::Start {
                    project: draft.project.expect("settled project"), destination: draft.destination.expect("settled destination"),
                    brief: draft.brief, mode: draft.mode, sentence,
                })
            }
            Settled::Wait(draft, reply) => {
                self.change_assistant(&assistant.id, |a| {
                    if interpreted && (a.revision != assistant.revision || a.paused || !a.pending_handoffs.is_empty()
                        || a.events.last().is_none_or(|e|e.id!=event_id || e.state!=crate::personal::EventState::Processing)) {
                        return Err("The conversation changed while I was checking. I haven’t started anything.".into());
                    }
                    if a.archived_at.is_some() || !a.events.iter().any(|e| e.id == event_id && matches!(e.state, crate::personal::EventState::Received | crate::personal::EventState::Processing)) {
                        return Err("The original reply is no longer active.".into());
                    }
                    // One open job at a time: a new request replaces the old one.
                    a.pending_handoffs.retain(|d| d.source_event_id == event_id);
                    if !a.pending_handoffs.iter().any(|d| d.id == draft.id) {
                        a.pending_handoffs.push(draft.clone());
                    }
                    Ok(())
                })?;
                Ok(HandoffResolution::Reply(reply))
            }
            Settled::Refuse(why) => Ok(HandoffResolution::Refuse(why)),
        }
    }

    pub(super) fn settle_handoff_selection(&self,a:&PersonalAssistant,draft:PendingHandoff)->Result<PendingHandoff,String>{
        if !draft.confirm_required || draft.missing!=HandoffSlot::Workers || draft.destination.as_ref().is_none_or(|d| d.workers.is_empty()) {
            return Ok(draft);
        }
        match self.settle_handoff(a, &self.handoff_choices(a)?, draft){
            Settled::Wait(next,_)=>Ok(next),
            Settled::Refuse(why)=>Err(why),
            Settled::Start(_)=>Err("This request still needs your confirmation.".into()),
        }
    }

    /// A batch can bypass the conversational picker only when the person
    /// assigned at least one agent. Each job is checked separately below.
    pub(crate) fn named_handoff_batch(&self, assistant: &PersonalAssistant, text: &str) -> Result<bool, String> {
        let authored = language::authored_words(text);
        Ok(authored == text.trim()
            && !intent::named_workers(&language::routing_words(authored), &self.handoff_choices(assistant)?.agent_names(), false).is_empty())
    }

    /// One of several jobs Alfred proposed from one clean message, held to the
    /// same rules as a single job: you named its project (or there is only
    /// one), it uses only agents you named, and every
    /// agent in its thread can run the mode. Returns the destination with ids.
    pub(crate) fn check_extra_delegation(&self, assistant: &PersonalAssistant, event_id: &str, project: &ProjectRef, brief: &str, destination: &TaskDestination, mode: TaskMode) -> Result<TaskDestination, String> {
        let (original, _) = Self::handoff_human_text(assistant, event_id)?;
        let text = language::authored_words(&original);
        if text.is_empty() { return Err("I couldn't verify your request for this job.".into()); }
        let choices = self.handoff_choices(assistant)?;
        let label = choices.project_label(project);
        let route = language::routing_words(text);
        let all_project_names = choices.project_names();
        let project_route = intent::strip_title_spans(text, &all_project_names);
        let excluded_projects = intent::negated_projects(&project_route, &all_project_names);
        let named = language::project(&project_route, &choices.projects, &all_project_names, false);
        let only = choices.projects.len() == 1 && choices.projects[0].0 == *project;
        let project_threads = choices.threads_in(Some(project));
        let ti = intent::thread_intent(text, &project_threads);
        let thread_named = destination.thread_id.as_ref().is_some_and(|id| ti.target == ThreadTarget::Picked(ThreadPick::Existing(id.clone())));
        if excluded_projects.contains(&project.workspace_id)
            || !choices.projects.iter().any(|(p, _)| p == project)
            || !(match named {
                Target::Assigned(p) => p == *project,
                Target::Unclear => false,
                Target::Absent => only || thread_named,
            })
        {
            return Err(format!("you didn't name {label} for one of the jobs, so I didn't start it."));
        }
        if destination.thread_id.as_ref().is_some_and(|id| ti.excluded_threads.contains(id))
            || (destination.new_thread && ti.excluded_new_thread)
        {
            return Err("one of the jobs used a conversation you excluded, so I didn't start it.".into());
        }
        // With a thread left out you may have meant that one, and there is no
        // plan to confirm here, so only a thread you asked for is used.
        let asked_for = || match &destination.thread_id {
            Some(id) => intent::names_thread(text, &project_threads, id),
            None => matches!(intent::thread_pick(text, &[]), Some(ThreadPick::New { .. })),
        };
        if choices.skipped_thread && !asked_for() {
            let job = destination.new_thread_title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(brief);
            let job = job.trim().lines().next().unwrap_or_default().chars().take(80).collect::<String>();
            return Err(format!("I can't open one of your saved threads, so I don't know where \"{job}\" should go. Send that job again and say which thread, or \"new thread\"."));
        }
        let mut destination = destination.clone();
        if !destination.workers.is_empty() {
            let all = choices.agent_names().into_iter().map(|n| super::WorkerChoice { id: n.id, name: n.name }).collect::<Vec<_>>();
            destination.workers = super::resolve_worker_words(&all, &destination.workers).ok_or("I couldn't tell which agents one of the jobs was for.")?;
        }
        let excluded_workers = intent::negated_workers(&route, &choices.agent_names());
        if let Some(blocked) = destination.workers.iter().find(|id| excluded_workers.contains(id)) {
            return Err(format!("one of the jobs used {}, who you excluded.", choices.name(blocked)));
        }
        let asked = intent::named_workers(&route, &choices.agent_names(), false);
        if destination.workers.is_empty() {
            let job = brief.lines().next().unwrap_or_default().chars().take(80).collect::<String>();
            return Err(format!("I didn’t start “{job}”. Send that job again and tell me who should take it."));
        }
        if let Some(extra) = destination.workers.iter().find(|id| !asked.contains(id)) {
            return Err(format!("one of the jobs used {}, who you didn't name.", choices.name(extra)));
        }
        if mode == TaskMode::Isolated {
            let present = match destination.thread_id.as_deref() {
                Some(id) => self.store().room(id).ok().flatten().map(|r| r.snapshot.participants).unwrap_or_default(),
                None => destination.workers.iter().filter_map(|id| choices.profile(id).cloned()).collect(),
            };
            let blocked = present.iter().filter(|p| !crate::assistant_isolation::isolated_capable(p)).map(|p| choices.name(p.id.as_str())).collect::<Vec<_>>();
            if !blocked.is_empty() {
                return Err(format!("{} can't work in a separate copy of {label}.", join_names(&blocked, "and")));
            }
        }
        Ok(destination)
    }

    /// The one-line plan, written here from saved names only.
    /// `starting` sentences go in the chat (bold title); the card's plan is plain text.
    fn handoff_plan(choices: &Choices, draft: &PendingHandoff, starting: bool) -> String {
        let destination = draft.destination.as_ref();
        let team = join_names(&destination.map(|d| d.workers.iter().map(|id| choices.name(id)).collect::<Vec<_>>()).unwrap_or_default(), "and");
        let project = draft.project.as_ref().map(|p| choices.project_label(p)).unwrap_or_default();
        let title = match destination {
            Some(d) if d.new_thread => d.new_thread_title.clone().unwrap_or_default(),
            Some(d) => d.thread_id.as_deref().and_then(|id| choices.thread(id)).map(|t| t.2.clone()).unwrap_or_default(),
            None => String::new(),
        };
        let target = if starting { format!("**{title}**") } else { format!("“{title}”") };
        let new = destination.is_some_and(|d| d.new_thread);
        let place = if draft.mode == TaskMode::ReadOnly {
            format!("in {project} with read-only access")
        } else {
            format!("in a separate copy of {project}")
        };
        let about = draft.referenced_request().filter(|_|!starting).map(|words|format!("For your earlier request “{words}”\n\n")).unwrap_or_default();
        match (starting,new) {
            (true,true) => format!("I’m starting {target} with {team} {place}."),
            (true,false) => format!("I’m asking {team} to continue in {target} {place}."),
            (false,true) => format!("{about}Should I start {target} with {team} {place}"),
            (false,false) => format!("{about}Should I ask {team} to continue in {target} {place}"),
        }
    }

    /// Decide the next step for a draft whose filled slots are already checked,
    /// enforcing live assistant access ceiling, project/thread validity, room
    /// membership, isolated capability, and persistent human exclusions.
    fn settle_handoff(&self, assistant: &PersonalAssistant, choices: &Choices, mut draft: PendingHandoff) -> Settled {
        draft.plan = None;
        draft.clarification = None;
        if assistant.workspace_config_version.is_some()
            && assistant
                .profile
                .as_ref()
                .is_some_and(|p| p.access == apex_core::Access::Read)
            && draft.mode != TaskMode::ReadOnly
        {
            draft.mode = TaskMode::ReadOnly;
            draft.confirm_required = true;
        }
        if draft
            .project
            .as_ref()
            .is_some_and(|p| draft.constraints.excluded_projects.contains(&p.workspace_id))
        {
            draft.project = None;
            draft.confirm_required = true;
            if let Some(d) = &mut draft.destination {
                d.thread_id = None;
            }
        }
        let Some(project) = draft.project.clone() else {
            draft.missing = HandoffSlot::Project;
            let labels = choices
                .projects
                .iter()
                .filter(|(p, _)| !draft.constraints.excluded_projects.contains(&p.workspace_id))
                .map(|(_, l)| l.clone())
                .take(4)
                .collect::<Vec<_>>();
            if labels.is_empty() {
                if !choices.disabled_projects.is_empty() {
                    let off = choices
                        .disabled_projects
                        .iter()
                        .map(|(_, l)| l.clone())
                        .take(4)
                        .collect::<Vec<_>>();
                    return Settled::Refuse(format!(
                        "I haven’t started yet: {} is switched off in my settings. Turn it on in Settings, then ask again.",
                        join_names(&off, "and")
                    ));
                }
                return Settled::Refuse("I haven’t started yet. Assign me a project in my settings on your computer, then ask again.".into());
            }
            return Settled::Wait(draft, format!("Which project: {}?", join_names(&labels, "or")));
        };
        if !choices.projects.iter().any(|(p,_)| p==&project) {
            draft.project=None;
            draft.confirm_required=true;
            if let Some(d)=&mut draft.destination {d.thread_id=None;}
            return self.settle_handoff(assistant, choices, draft);
        }
        let label = choices.project_label(&project);
        let project_names = choices.project_names().into_iter().filter(|n| n.id == project.workspace_id).collect::<Vec<_>>();
        let threads = choices.threads_in(Some(&project));
        if let Some(d) = &mut draft.destination {
            if d.thread_id
                .as_ref()
                .is_some_and(|id| draft.constraints.excluded_threads.contains(id))
            {
                d.thread_id = None;
                draft.confirm_required = true;
            }
            if d.new_thread && draft.constraints.excluded_new_thread {
                d.new_thread = false;
                d.new_thread_title = None;
                draft.confirm_required = true;
            }
            if !draft.constraints.excluded_workers.is_empty()
                && d.workers
                    .iter()
                    .any(|id| draft.constraints.excluded_workers.contains(id))
            {
                d.workers
                    .retain(|id| !draft.constraints.excluded_workers.contains(id));
                draft.confirm_required = true;
            }
        }
        // A project with no threads yet can only take a new one unless the human excluded new threads.
        if threads.is_empty()
            && !choices.skipped_thread
            && !draft.constraints.excluded_new_thread
            && draft.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none())
        {
            let workers = draft.destination.take().map(|d| d.workers).unwrap_or_default();
            draft.destination = Some(TaskDestination { thread_id: None, workers, new_thread: true, new_thread_title: intent::new_title_in(language::authored_words(&draft.original_request), &project_names).or_else(|| intent::topic_title(language::authored_words(&draft.original_request))) });
        }
        let Some(mut destination) = draft.destination.clone().filter(|d| d.new_thread || d.thread_id.is_some()) else {
            draft.missing = HandoffSlot::Thread;
            if threads.is_empty() {
                if draft.constraints.excluded_new_thread {
                    return Settled::Wait(draft, format!("There aren’t any existing conversations in {label} yet. Should I start a new thread?"));
                }
                return Settled::Wait(draft, choices.ask_where(&project));
            }
            let eligible_recent = threads
                .iter()
                .rev()
                .filter(|t| !draft.constraints.excluded_threads.contains(&t.id))
                .take(2)
                .map(|t| t.name.clone())
                .collect::<Vec<_>>();
            if eligible_recent.is_empty() {
                return Settled::Wait(draft, format!("Should I start a new thread in {label}?"));
            }
            return Settled::Wait(draft, format!("New thread, or add it to {}?", join_names(&eligible_recent, "or")));
        };

        if destination.new_thread && destination.new_thread_title.as_ref().is_some_and(|s| s.len() > 200 || s.chars().any(char::is_control)) {
            destination.new_thread_title = None;
            draft.destination = Some(destination);
            draft.missing = HandoffSlot::Thread;
            return Settled::Wait(draft, "That title won’t fit. What shorter name would you like to use?".into());
        }
        if destination.new_thread && destination.new_thread_title.as_deref().is_none_or(|t| t.trim().is_empty()) {
            draft.destination = Some(destination);
            draft.missing = HandoffSlot::Thread;
            return Settled::Wait(draft, "What should I call the new thread?".into());
        }
        // Existing thread: the job runs with that thread's participants.
        let room = destination.thread_id.as_deref().and_then(|id| choices.thread(id)).filter(|(p,..)|p==&project).cloned();
        if !destination.new_thread && room.as_ref().is_none_or(|(.., members)| members.is_empty()) {
            let question = match &room {
                Some((_, _, title, _)) if choices.agents.is_empty() =>
                    format!("No one in {title} can take this job. Add a text agent there or name another thread."),
                Some((_, _, title, _)) =>
                    format!("No one in {title} can take this job. Which other thread should I use? You can say “new thread”."),
                None => format!("I can’t find that conversation in {label} anymore. Which thread should I use?"),
            };
            destination.thread_id = None;
            draft.destination = Some(destination);
            draft.missing = HandoffSlot::Thread;
            draft.confirm_required = true;
            draft.plan = None;
            return Settled::Wait(draft, question);
        }
        // An agent you named that can't come along is said out loud, and the
        // rest waits for Start instead of starting without them.
        let mut excluded = String::new();
        if let Some((_, _, title, members)) = &room {
            let outsiders = destination.workers.iter().filter(|id| !members.contains(id)).map(|id| choices.name(id)).collect::<Vec<_>>();
            destination.workers.retain(|id| members.contains(id));
            if !outsiders.is_empty() && !destination.workers.is_empty() {
                excluded = format!("{} isn't in {title}", join_names(&outsiders, "and"));
                draft.confirm_required = true;
            }
            if destination.workers.is_empty() {
                draft.destination = Some(destination);
                draft.missing = HandoffSlot::Workers;
                let names = members.iter()
                    .filter(|id| !draft.constraints.excluded_workers.contains(id))
                    .map(|id| choices.name(id)).collect::<Vec<_>>();
                if names.is_empty() {
                    draft.missing = HandoffSlot::Thread;
                    draft.destination = None;
                    return Settled::Wait(draft, format!("No other agents are available in {title}. Which other thread should I use? You can say “new thread”."));
                }
                let lead = if outsiders.is_empty() { String::new() } else { format!("{} isn't in {title}. ", join_names(&outsiders, "and")) };
                if let [name] = names.as_slice() {
                    return Settled::Wait(draft, format!("{lead}Who in {title} should take it? {name} is the only option here. Say “new thread” to choose someone else."));
                }
                return Settled::Wait(draft, format!("{lead}Who in {title} should take it: {}? Or say new thread.", join_names(&names, "or")));
            }
        } else {
            // A new thread is built from saved agents only.
            let unsaved = destination.workers.iter().filter(|id| choices.profile(id).is_none()).map(|id| choices.name(id)).collect::<Vec<_>>();
            destination.workers.retain(|id| choices.profile(id).is_some());
            if !unsaved.is_empty() && destination.workers.is_empty() {
                draft.destination = Some(destination);
                draft.missing = HandoffSlot::Workers;
                let names = choices.agents.iter().map(|p| p.display_name.clone()).take(4).collect::<Vec<_>>();
                if names.is_empty() {
                    return Settled::Refuse("I didn't start anything: you have no saved agents I can put in a new thread. Add an agent first, or add the job to an existing thread.".into());
                }
                return Settled::Wait(draft, format!("{} isn't one of your saved agents, so it can't join a new thread. Who should take it: {}?", join_names(&unsaved, "and"), join_names(&names, "or")));
            }
            if !unsaved.is_empty() {
                excluded = format!("{} isn't one of your saved agents, so it can't join a new thread", join_names(&unsaved, "and"));
                draft.confirm_required = true;
            }
        }
        if room.is_none() && destination.workers.is_empty() {
            draft.destination = Some(destination);
            draft.missing = HandoffSlot::Workers;
            let mut names = choices
                .agents
                .iter()
                .filter(|p| {
                    !draft
                        .constraints
                        .excluded_workers
                        .contains(&p.id.to_string())
                })
                .filter(|p| {
                    draft.mode == TaskMode::ReadOnly || crate::assistant_isolation::isolated_capable(p)
                })
                .map(|p| p.display_name.clone())
                .take(4)
                .collect::<Vec<_>>();
            if names.is_empty() {
                names = choices
                    .agents
                    .iter()
                    .filter(|p| {
                        !draft
                            .constraints
                            .excluded_workers
                            .contains(&p.id.to_string())
                    })
                    .map(|p| p.display_name.clone())
                    .take(4)
                    .collect();
            }
            if names.is_empty() {
                if !choices.agents.is_empty() {
                    return Settled::Wait(
                        draft,
                        "None of your other saved agents are available. Which saved agent should take it?"
                            .into(),
                    );
                }
                return Settled::Refuse("I didn't start anything: you have no saved agents I can put in a new thread. Add an agent first, or add the job to an existing thread.".into());
            }
            return Settled::Wait(draft, format!("Who should take it: {}?", join_names(&names, "or")));
        }

        // A separate copy needs every agent that will be in the thread to support it.
        if draft.mode == TaskMode::Isolated {
            // Start-up checks every participant in the room, so this does too.
            let present = match destination.thread_id.as_deref() {
                Some(id) => self.store().room(id).ok().flatten().map(|r| r.snapshot.participants).unwrap_or_default(),
                None => destination.workers.iter().filter_map(|id| choices.profile(id).cloned()).collect(),
            };
            let blocked = present.iter().filter(|p| !crate::assistant_isolation::isolated_capable(p)).map(|p| p.id.to_string()).collect::<Vec<_>>();
            if !blocked.is_empty() {
                let blocked_names = join_names(&blocked.iter().map(|id| choices.name(id)).collect::<Vec<_>>(), "and");
                if let Some((_, _, title, _)) = &room {
                    if draft.constraints.excluded_new_thread {
                        draft.destination = Some(destination);
                        draft.confirm_required = true;
                        draft.missing = HandoffSlot::Confirm;
                        draft.plan = None;
                        draft.clarification = Some(Box::new(HandoffClarification {
                            mode: Some(TaskMode::ReadOnly),
                            choose_mode: true,
                            ..Default::default()
                        }));
                        return Settled::Wait(
                            draft,
                            format!(
                                "{blocked_names} can’t work in a separate copy of {label} from {title}, and you asked not to start a new thread. Should I run read-only in {title}, or start a new thread in a separate copy?"
                            ),
                        );
                    }
                }
                // The person already turned down a replacement for this job.
                // Don't pick another agent for them: keep theirs and offer
                // the one thing those agents can do here.
                let declined_swap = draft.constraints.excluded_workers.iter().any(|id| {
                    choices.profile(id).is_some_and(crate::assistant_isolation::isolated_capable)
                });
                if declined_swap && room.is_none() && destination.workers.iter().all(|id| blocked.contains(id)) {
                    // The offer is read-only with these agents only: naming
                    // someone else answers a different question.
                    draft.clarification = Some(Box::new(HandoffClarification {
                        mode: Some(TaskMode::ReadOnly),
                        workers: Some(destination.workers.clone()),
                        ..Default::default()
                    }));
                    draft.destination = Some(destination);
                    draft.confirm_required = true;
                    draft.missing = HandoffSlot::Confirm;
                    draft.plan = None;
                    return Settled::Wait(
                        draft,
                        format!("{blocked_names} can’t work in a separate copy of {label}. Should I have {blocked_names} do it with read-only access instead?"),
                    );
                }
                let able = destination
                    .workers
                    .iter()
                    .filter(|id| {
                        !blocked.contains(id)
                            && !draft.constraints.excluded_workers.contains(id)
                            && choices
                                .profile(id)
                                .is_some_and(crate::assistant_isolation::isolated_capable)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                let suggestion = if able.is_empty() {
                    choices
                        .agents
                        .iter()
                        .find(|p| {
                            !draft
                                .constraints
                                .excluded_workers
                                .contains(&p.id.to_string())
                                && crate::assistant_isolation::isolated_capable(p)
                        })
                        .map(|p| vec![p.id.to_string()])
                        .unwrap_or_default()
                } else {
                    able
                };
                if suggestion.is_empty() {
                    return Settled::Refuse(format!("I didn't start anything: {blocked_names} can't work in a separate copy of {label}, and none of your other agents can either."));
                }
                let why = if let Some((_, _, title, _)) = &room {
                    destination = TaskDestination { thread_id: None, workers: suggestion, new_thread: true, new_thread_title: Some(title.clone()) };
                    format!("{blocked_names} can’t work in a separate copy of {label} from the existing thread. This would create a new one.")
                } else {
                    destination.workers = suggestion;
                    format!("{blocked_names} can’t work in a separate copy of {label}.")
                };
                draft.destination = Some(destination);
                draft.confirm_required = true;
                draft.missing = HandoffSlot::Confirm;
                let plan = Self::handoff_plan(choices, &draft, false);
                let ask = format!("{why} {plan}?");
                draft.plan = Some(plan);
                return Settled::Wait(draft, ask);
            }
        }

        draft.destination = Some(destination);
        if draft.confirm_required {
            draft.missing = HandoffSlot::Confirm;
            let plan = Self::handoff_plan(choices, &draft, false);
            draft.plan = Some(plan.clone());
            let lead = if excluded.is_empty() { String::new() } else { format!("{excluded}. ") };
            return Settled::Wait(draft, format!("{lead}{plan}?"));
        }
        Settled::Start(draft)
    }

    /// A reply while a draft is open. `Some(reply)` when it was about the
    /// draft; `None` hands the message to Alfred (the caller decides whether
    /// to set the draft aside first).
    #[inline(never)]
    pub(crate) fn personal_handoff_follow_up(self: &std::sync::Arc<Self>, assistant: &PersonalAssistant, event_id: &str, text: &str) -> Result<Option<String>, String> {
        let [draft] = assistant.pending_handoffs.as_slice() else { return Ok(None) };
        let choices = self.handoff_choices(assistant)?;
        // A bare yes can't identify an agent, even if there is only one.
        if draft.missing == HandoffSlot::Workers && draft.clarification.is_none() && intent::confirms(text) {
            return self.represent_handoff(assistant, event_id, false).map(Some);
        }
        if intent::confirms(text)
            && (draft.missing == HandoffSlot::Confirm || draft.clarification.is_some())
        {
            if !draft.ready_for_consent() {
                return self.represent_handoff(assistant, event_id, true).map(Some);
            }
            return match self.recheck_confirmed(&assistant.id, draft, Some(event_id))? {
                Ok((ready, live_choices)) => self.start_handoff_draft(assistant, &live_choices, ready, event_id).map(Some),
                Err(why) => Ok(Some(why)),
            };
        }
        let naming = draft.missing == HandoffSlot::Thread && draft.destination.as_ref().is_some_and(|d| d.new_thread && d.new_thread_title.is_none());
        let text = language::authored_words(text);
        if draft.missing == HandoffSlot::Project
            && choices.projects.is_empty()
            && !choices.disabled_projects.is_empty()
        {
            if refine::declines_blocked_plan(text) {
                self.replace_handoff_draft(&assistant.id, draft, None)?;
                return Ok(Some("Okay, I dropped that request.".into()));
            }
            let disabled_names = choices.disabled_project_names();
            let named_off = matches!(
                language::project(text, &choices.disabled_projects, &disabled_names, true),
                Target::Assigned(_)
            );
            if intent::confirms(text) || named_off {
                let mut paused = draft.clone();
                paused.revision = paused.revision.checked_add(1).ok_or("The request changed.")?;
                paused.confirm_required = true;
                paused.plan = None;
                paused.clarification = None;
                paused.selection_event_ids.push(format!("reply:{event_id}"));
                paused.updated_at_ms = crate::personal::now();
                self.replace_handoff_draft(&assistant.id, draft, Some(paused))?;
                let names: Vec<String> = choices
                    .disabled_projects
                    .iter()
                    .map(|(_, l)| l.clone())
                    .take(4)
                    .collect();
                return Ok(Some(format!(
                    "I haven’t started anything: {} is switched off in my settings. Turn it on in Settings and let me know, or tell me to drop this request.",
                    join_names(&names, "and")
                )));
            }
        }
        let agents = choices.agent_names();
        let all_project_names = choices.project_names();
        let rename_title = intent::rename_title_in(text, &all_project_names);
        let title = if naming && !intent::requests_work(text) && !intent::confirms(text)
            && (language::title_value(text).is_some() || intent::named_workers(text, &agents, false).is_empty()) {
            language::literal_title(text)
        } else { None };
        let has_explicit_title_or_rename =
            (title.is_some() && language::title_value(text).is_some())
                || rename_title.is_some()
                || intent::new_title(text).is_some();
        if naming && title.is_none() && intent::title_after_cue(text).is_none() && rename_title.is_none()
            && !language::clear_assignment(text,&agents) && Self::current_handoff_question(assistant,event_id).is_some() {
            return Ok(None);
        }
        let route = language::routing_words(if title.is_some() { "" } else { text });
        let capped = crate::assistant_delegation::human_handoff_mode(&route, draft.mode);
        let affirms_read_only =
            crate::assistant_delegation::human_handoff_mode(&route, TaskMode::Isolated)
                == TaskMode::ReadOnly;
        let bare = matches!(draft.missing, HandoffSlot::Workers | HandoffSlot::Confirm);
        let mut named = intent::named_workers(&route, &agents, bare);
        let kept = if bare { choices.kept_agents(text) } else { vec![] };
        for id in &kept {
            if !named.contains(id) {
                named.push(id.clone());
            }
        }
        let explicitly_assigned =
            !named.is_empty() && intent::named_workers(&route, &agents, false) == named;
        let project_route = if title.is_some() {
            String::new()
        } else {
            intent::strip_title_spans(text, &all_project_names)
        };
        let target = language::project(
            &project_route,
            &choices.projects,
            &all_project_names,
            draft.missing == HandoffSlot::Project,
        );
        let thread_target_in = |project: Option<&ProjectRef>| -> ThreadTarget {
            let threads = choices.threads_in(project);
            match intent::thread_target(text, &threads) {
                ThreadTarget::Absent if draft.missing == HandoffSlot::Thread => {
                    intent::bare_choice(text, &threads)
                        .map(|id| ThreadTarget::Picked(ThreadPick::Existing(id)))
                        .unwrap_or(ThreadTarget::Absent)
                }
                other => other,
            }
        };
        let pick = if title.is_some() {
            ThreadTarget::Absent
        } else {
            match &target {
                Target::Assigned(p) => thread_target_in(Some(p)),
                Target::Unclear => thread_target_in(None),
                Target::Absent => {
                    let clarify_proj = draft.clarification.as_deref().and_then(|c| c.project.as_ref());
                    if clarify_proj.is_some() && clarify_proj != draft.project.as_ref() {
                        match thread_target_in(clarify_proj) {
                            ThreadTarget::Picked(p) => ThreadTarget::Picked(p),
                            other => match thread_target_in(draft.project.as_ref()) {
                                ThreadTarget::Picked(p) => ThreadTarget::Picked(p),
                                second => if other == ThreadTarget::Unresolved || second == ThreadTarget::Unresolved {
                                    ThreadTarget::Unresolved
                                } else {
                                    ThreadTarget::Absent
                                },
                            },
                        }
                    } else {
                        thread_target_in(draft.project.as_ref())
                    }
                }
            }
        };
        if title.is_none()
            && rename_title.is_none()
            && matches!(target, Target::Absent)
            && pick == ThreadTarget::Absent
            && draft.missing == HandoffSlot::Confirm
        {
            let threads = choices.threads_in(draft.project.as_ref());
            if let Some(shared) = language::ambiguous_agent_or_thread(&route, &agents, &threads) {
                let mut paused = draft.clone();
                paused.revision = paused.revision.checked_add(1).ok_or("The request changed.")?;
                paused.confirm_required = true;
                paused.plan = None;
                paused.clarification = None;
                paused.selection_event_ids.push(format!("reply:{event_id}"));
                paused.updated_at_ms = crate::personal::now();
                self.replace_handoff_draft(&assistant.id, draft, Some(paused))?;
                return Ok(Some(format!(
                    "Did you mean the agent {shared} or the existing conversation “{shared}”?"
                )));
            }
        }
        // Pure questions or non-assignment worker mentions hand off to Alfred's dialogue.
        let pure_question = text.trim_end().ends_with('?') && !intent::requests_work(&route);
        if !named.is_empty()
            && !language::clear_assignment(&route, &agents)
            && !((!pure_question || affirms_read_only) && explicitly_assigned)
            && (pure_question || kept.is_empty())
        {
            return Ok(None);
        }
        let (thread_patch, unclear_thread) = if let Some(t) = title {
            (Some(ClarificationThread::RenameNew { title: t.to_owned() }), false)
        } else {
            match pick {
                ThreadTarget::Picked(ThreadPick::Existing(thread_id)) => {
                    (Some(ClarificationThread::Existing { thread_id }), false)
                }
                ThreadTarget::Picked(ThreadPick::New { title: pick_title }) => {
                    let explicit_title =
                        intent::new_title_in(text, &all_project_names).or(rename_title.clone()).or(pick_title);
                    let patch = if draft.destination.as_ref().is_some_and(|d| d.new_thread) {
                        match explicit_title {
                            Some(t) => ClarificationThread::RenameNew { title: t },
                            None => ClarificationThread::New { title: None },
                        }
                    } else {
                        ClarificationThread::New {
                            title: explicit_title,
                        }
                    };
                    (Some(patch), false)
                }
                ThreadTarget::Unresolved => (None, true),
                ThreadTarget::Absent => {
                    if let Some(t) = rename_title {
                        (Some(ClarificationThread::RenameNew { title: t }), false)
                    } else {
                        (None, false)
                    }
                }
            }
        };
        let (project_patch, unclear_project) = match target {
            Target::Assigned(p) => (Some(p), false),
            Target::Unclear => (None, true),
            Target::Absent => (None, false),
        };
        let mode_patch = if affirms_read_only || capped != draft.mode {
            Some(if affirms_read_only { TaskMode::ReadOnly } else { capped })
        } else {
            None
        };
        let all_thread_intent = if title.is_some() {
            intent::ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec![],
                excluded_new_thread: false,
            }
        } else {
            intent::thread_intent(text, &choices.threads_in(None))
        };
        let keep = refine::extract_keep_flags(text);
        let mut patch = refine::HandoffPatch {
            mode: mode_patch,
            prefers_read_only: !keep.mode && refine::prefers_read_only_review(text),
            project: project_patch,
            unclear_project,
            thread: thread_patch,
            unclear_thread,
            workers: (!named.is_empty()).then(|| named.clone()),
            rejected_workers: intent::negated_workers(&route, &agents).into_iter().filter(|id| !kept.contains(id)).collect(),
            rejected_threads: all_thread_intent.excluded_threads,
            rejected_new_thread: all_thread_intent.excluded_new_thread,
            rejected_projects: intent::negated_projects(&project_route, &all_project_names),
            avoid_separate_copy: refine::human_avoided_separate_copy(text),
            keep,
            affirms_clarification: refine::affirms_clarification_lead(text),
            explicit_choice: false,
            human_authored: true,
        };
        // Only treat clearly_not_work as a handoff exit when the user did NOT
        // supply an explicit handoff correction (e.g. "Don't name it X, retitle it to Y").
        if intent::clearly_not_work(text)
            && !has_explicit_title_or_rename
            && !patch.has_action()
        {
            return Ok(None);
        }
        // Pure questions ("Rename the title to hem?", "What about hem?") always
        // go to Alfred's dialogue rather than mutating the draft directly.
        if pure_question {
            return Ok(None);
        }
        let mut suggestion: Option<String> = None;
        let outcome = match choices.apply_reply_patch(draft, &patch, true, false) {
            refine::PatchOutcome::NoChange if named.is_empty() && bare => {
                if let Some(id) = language::similar_name(&route, &agents) {
                    suggestion = Some(id.clone());
                    named.push(id);
                    patch.workers = Some(named);
                    choices.apply_reply_patch(draft, &patch, true, false)
                } else {
                    refine::PatchOutcome::NoChange
                }
            }
            other => other,
        };
        if matches!(outcome, refine::PatchOutcome::NoChange)
            && !patch.has_action()
            && draft.missing == HandoffSlot::Confirm
            && refine::affirms_keep_current_plan(text)
        {
            return self.represent_handoff(assistant, event_id, false).map(Some);
        }
        let (mut next, applied_clarification) = match outcome {
            refine::PatchOutcome::Applied {
                next,
                applied_clarification,
            } => (next, applied_clarification),
            refine::PatchOutcome::AskMode => {
                let mut paused = draft.clone();
                paused.revision = paused.revision.checked_add(1).ok_or("The request changed.")?;
                paused.confirm_required = true;
                paused.plan = None;
                paused.selection_event_ids.push(format!("reply:{event_id}"));
                paused.updated_at_ms = crate::personal::now();
                self.replace_handoff_draft(&assistant.id, draft, Some(paused))?;
                return Ok(Some(refine::ASK_MODE_CHOICE.into()));
            }
            refine::PatchOutcome::Invalid | refine::PatchOutcome::NoChange => return Ok(None),
        };
        let only_mode_changed = next.mode != draft.mode
            && next.project == draft.project
            && next.destination == draft.destination;
        let has_clarified_workers = applied_clarification
            && next.destination.as_ref().is_some_and(|d| !d.workers.is_empty());
        if only_mode_changed
            && !has_clarified_workers
            && draft.missing == HandoffSlot::Workers
            && Self::current_handoff_question(assistant, event_id).is_some()
        {
            return Ok(None);
        }
        if suggestion.is_some() {
            next.confirm_required = true;
        }
        if suggestion.is_none() {
            choices.note_declined_swap(draft, &mut next);
        }
        next.revision = next.revision.checked_add(1).ok_or("The request changed.")?;
        next.updated_at_ms = crate::personal::now();
        next.selection_event_ids.push(format!("reply:{event_id}"));
        let settled = if unclear_thread
            && next.project.is_some()
            && next.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none())
            && choices.threads_in(next.project.as_ref()).is_empty()
        {
            let label = choices.project_label(next.project.as_ref().expect("checked project"));
            next.missing = HandoffSlot::Thread;
            next.confirm_required = true;
            Settled::Wait(
                next,
                format!("I can’t find that conversation in {label}. Which thread should I use? You can say “new thread”."),
            )
        } else {
            self.settle_handoff(assistant, &choices, next)
        };
        match settled {
            Settled::Start(ready) => self.start_handoff_draft(assistant, &choices, ready, event_id).map(Some),
            Settled::Wait(ready, reply) => {
                let words = if let (Some(id),Some(plan)) = (suggestion, &ready.plan) {
                    format!("I think you meant {}. {plan}?", choices.name(&id))
                } else { reply };
                self.replace_handoff_draft(&assistant.id, draft, Some(ready))?;
                Ok(Some(words))
            }
            Settled::Refuse(why) => {
                self.replace_handoff_draft(&assistant.id, draft, None)?;
                Ok(Some(why))
            }
        }
    }

    /// Swap the open draft for `next` (or drop it), if nobody changed it meanwhile.
    pub(crate) fn replace_handoff_draft(&self, assistant_id: &str, current: &PendingHandoff, next: Option<PendingHandoff>) -> Result<(), String> {
        self.change_assistant(assistant_id, |a| {
            let Some(slot) = a.pending_handoffs.iter_mut().find(|d| d.id == current.id) else { return Err("That handoff was cancelled or replaced.".into()) };
            if slot.revision != current.revision { return Err("That handoff changed while you were answering. Try again.".into()) }
            match next {
                Some(next) => *slot = next,
                None => a.pending_handoffs.retain(|d| d.id != current.id),
            }
            Ok(())
        })
    }

    /// Start a settled draft. A worker still waiting on a question makes a
    /// bare "yes" ambiguous, so that case asks instead of starting.
    fn start_handoff_draft(self: &std::sync::Arc<Self>, assistant: &PersonalAssistant, choices: &Choices, draft: PendingHandoff, event_id: &str) -> Result<String, String> {
        let original = assistant.pending_handoffs.iter().find(|d| d.id == draft.id).cloned().ok_or("That handoff was cancelled or replaced.")?;
        let (Some(project), Some(destination)) = (draft.project.clone(), draft.destination.clone()) else { return Err("That handoff isn't ready yet.".into()) };
        let sentence = Self::handoff_plan(choices, &draft, true);
        let confirming = original.missing == HandoffSlot::Confirm && draft.revision == original.revision;
        let prep = match self.prepare_resolved_personal_handoff(
            &assistant.id,
            &draft.source_event_id,
            draft.brief.clone(),
            project,
            destination,
            draft.mode,
            sentence,
        ) {
            Ok(prep) => prep,
            Err(why) => return Ok(format!("I couldn't start it: {why}")),
        };
        match self.consume_and_stage_chat_handoff(assistant, &original, event_id, confirming, &prep)? {
            start::ConsumeChatHandoff::Skipped | start::ConsumeChatHandoff::Held => return Ok(String::new()),
            start::ConsumeChatHandoff::Staged => {}
        }
        let outcome = match prep {
            crate::personal_worker::ResolvedHandoffPrep::AlreadyAdmitted(id) => Ok(id),
            crate::personal_worker::ResolvedHandoffPrep::AlreadyPrepared { asked, request_id, saved } => {
                self.finish_resolved_personal_handoff(&assistant.id, &draft.source_event_id, &request_id, &asked, Some(saved), Some(event_id))
            }
            crate::personal_worker::ResolvedHandoffPrep::Stage { asked, request_id, .. } => {
                self.finish_resolved_personal_handoff(&assistant.id, &draft.source_event_id, &request_id, &asked, None, Some(event_id))
            }
        };
        match outcome {
            Ok(_) => Ok(String::new()),
            Err(why) => {
                if self.offer_rejected_handoff(assistant, draft.clone(), Some(event_id))? {
                    return Ok(String::new());
                }
                self.change_assistant(&assistant.id, |a| {
                    if !self.reply_is_stopped(a, &draft.source_event_id) {
                        a.post("assistant", "chat", format!("I couldn't start it: {why}"), None, Some(event_id.to_owned()), crate::personal::now());
                    }
                    Ok(())
                })?;
                Ok(String::new())
            }
        }
    }

    /// Re-check a plan the human just confirmed (tap or "yes"): an agent,
    /// thread, project, tools setting, or access mode may have changed since it
    /// was shown. Rebuilds live `Choices` from current Host state. The inner
    /// `Err` is the reply to give when it changed or can no longer start.
    fn recheck_confirmed(&self, assistant_id: &str, draft: &PendingHandoff, reply_event: Option<&str>) -> Result<Result<(PendingHandoff, Choices), String>, String> {
        let live_assistant = self.personal_get(assistant_id)?;
        if live_assistant.paused || live_assistant.archived_at.is_some() {
            return Ok(Err("I didn't start anything: I'm paused.".into()));
        }
        if !draft.retained(&live_assistant) {
            self.replace_handoff_draft(assistant_id,draft,None)?;
            return Ok(Err("That earlier request is no longer here. What would you like me to ask the agent?".into()));
        }
        let live_choices = self.handoff_choices(&live_assistant)?;
        let (mut ready,question) = match self.settle_handoff(&live_assistant, &live_choices, draft.clone()) {
            Settled::Start(ready) => (ready,"What would you like to change?".to_owned()),
            Settled::Wait(ready, question) => (ready,question),
            Settled::Refuse(why) => {
                self.replace_handoff_draft(assistant_id, draft, None)?;
                return Ok(Err(why));
            }
        };
        if ready.missing != HandoffSlot::Confirm || ready.destination != draft.destination || ready.project != draft.project || ready.mode != draft.mode || ready.plan != draft.plan {
            if let Some(event)=reply_event { ready.selection_event_ids.push(format!("reply:{event}")); }
            ready.revision=draft.revision.checked_add(1).ok_or("The request changed.")?;
            ready.confirm_required=true;
            self.replace_handoff_draft(assistant_id, draft, Some(ready))?;
            return Ok(Err(format!("The plan changed, so I haven’t started. {question}")));
        }
        Ok(Ok((draft.clone(), live_choices)))
    }

    /// A tap on Start or Cancel from the app. Returns the started task id.
    #[cfg(test)]
    pub(crate) fn personal_handoff_tap(self: &std::sync::Arc<Self>, assistant_id: &str, draft_id: &str, expected_revision: u64, start: bool) -> Result<Option<String>, String> {
        match self.personal_handoff_tap_with_receipt(assistant_id, draft_id, expected_revision, start, None)? {
            TapOutcome::Cancelled => Ok(None),
            TapOutcome::Started(id) => Ok(Some(id)),
            TapOutcome::AlreadyRecorded(_) => unreachable!("no receipt record supplied"),
        }
    }

    /// Atomically consumes a tapped Start or Cancel alongside its durable
    /// handoff preparation and selection receipt, so a crash between disk
    /// writes can neither lose the approval nor misreport a retry as cancelled.
    pub(crate) fn personal_handoff_tap_with_receipt(
        self: &std::sync::Arc<Self>,
        assistant_id: &str,
        draft_id: &str,
        expected_revision: u64,
        start: bool,
        receipt_record: Option<(&str, &super::HandoffSelectInput)>,
    ) -> Result<TapOutcome, String> {
        if !start {
            return self.change_assistant(assistant_id, |a| {
                if let Some((key, input)) = receipt_record {
                    if let Some(saved) = a.extra.get("handoffSelectReceipts").and_then(|r| r.get(key)).cloned() {
                        let (previous, receipt): (super::HandoffSelectInput, super::HandoffSelectReceipt) =
                            serde_json::from_value(saved).map_err(|e| e.to_string())?;
                        if previous != *input {
                            return Err("Selection request id belongs to a different selection.".into());
                        }
                        return Ok(TapOutcome::AlreadyRecorded(receipt));
                    }
                }
                let draft = a
                    .pending_handoffs
                    .iter()
                    .find(|d| d.id == draft_id && d.assistant_id == a.id && d.host_id == a.host_id)
                    .ok_or("That handoff was cancelled or replaced.")?;
                if draft.revision != expected_revision {
                    return Err("That handoff changed. Look at the newest plan.".into());
                }
                a.pending_handoffs.retain(|d| d.id != draft_id);
                if let Some((key, input)) = receipt_record {
                    let receipt = super::HandoffSelectReceipt {
                        draft: None,
                        task_id: None,
                        task_revision: None,
                        duplicate: false,
                    };
                    let records = a.extra.entry("handoffSelectReceipts").or_insert_with(|| serde_json::json!({}));
                    records
                        .as_object_mut()
                        .ok_or("Invalid selection receipts.")?
                        .insert(key.to_owned(), serde_json::json!([input, receipt]));
                }
                Ok(TapOutcome::Cancelled)
            });
        }
        let existing_receipt = |a: &PersonalAssistant| -> Result<Option<super::HandoffSelectReceipt>, String> {
            let Some((key, input)) = receipt_record else {
                return Ok(None);
            };
            let Some(saved) = a.extra.get("handoffSelectReceipts").and_then(|r| r.get(key)).cloned() else {
                return Ok(None);
            };
            let (previous, receipt): (super::HandoffSelectInput, super::HandoffSelectReceipt) =
                serde_json::from_value(saved).map_err(|e| e.to_string())?;
            if previous != *input {
                return Err("Selection request id belongs to a different selection.".into());
            }
            Ok(Some(receipt))
        };
        let assistant = self.personal_get(assistant_id)?;
        if let Some(existing) = existing_receipt(&assistant)? {
            return Ok(TapOutcome::AlreadyRecorded(existing));
        }
        let draft = match assistant
            .pending_handoffs
            .iter()
            .find(|d| d.id == draft_id && d.assistant_id == assistant.id && d.host_id == assistant.host_id)
            .cloned()
        {
            Some(draft) => draft,
            None => {
                if let Some(existing) = existing_receipt(&self.personal_get(assistant_id)?)? {
                    return Ok(TapOutcome::AlreadyRecorded(existing));
                }
                return Err("That handoff was cancelled or replaced.".into());
            }
        };
        if draft.revision != expected_revision {
            return Err("That handoff changed. Look at the newest plan.".into());
        }
        if !draft.ready_for_consent() {
            return Err("That handoff still needs an answer in the chat.".into());
        }
        let (ready, choices) = match self.recheck_confirmed(assistant_id, &draft, None) {
            Ok(Ok(pair)) => pair,
            Ok(Err(why)) | Err(why) => {
                if let Some(existing) = existing_receipt(&self.personal_get(assistant_id)?)? {
                    return Ok(TapOutcome::AlreadyRecorded(existing));
                }
                return Err(why);
            }
        };
        let (Some(project), Some(destination)) = (ready.project.clone(), ready.destination.clone()) else {
            return Err("That handoff isn't ready yet.".into());
        };
        let sentence = Self::handoff_plan(&choices, &ready, true);
        let prep = match self.prepare_resolved_personal_handoff(
            assistant_id,
            &ready.source_event_id,
            ready.brief.clone(),
            project,
            destination,
            ready.mode,
            sentence,
        ) {
            Ok(prep) => prep,
            Err(why) => {
                if let Some(existing) = existing_receipt(&self.personal_get(assistant_id)?)? {
                    return Ok(TapOutcome::AlreadyRecorded(existing));
                }
                return Err(why);
            }
        };
        let recorded = self.change_assistant(assistant_id, |a| {
            if let Some(existing) = existing_receipt(a)? {
                return Ok(Some(existing));
            }
            let slot = a
                .pending_handoffs
                .iter()
                .find(|d| d.id == draft.id && d.assistant_id == a.id && d.host_id == a.host_id)
                .ok_or("That handoff was cancelled or replaced.")?;
            if slot.revision != expected_revision || *slot != draft {
                return Err("That handoff changed. Look at the newest plan.".into());
            }
            if let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = &prep {
                self.stage_resolved_personal_handoff_locked(
                    a,
                    &ready.source_event_id,
                    prepared,
                    *retryable,
                )?;
            }
            a.pending_handoffs.retain(|d| d.id != draft.id);
            if let Some((key, input)) = receipt_record {
                let records = a.extra.entry("handoffSelectReceipts").or_insert_with(|| serde_json::json!({}));
                let map = records.as_object_mut().ok_or("Invalid selection receipts.")?;
                // Finalize any older unfinished confirm receipt for this draft so a
                // previously rejected revision cannot claim the new revision's task.
                for value in map.values_mut() {
                    if let Ok((prev, mut prev_receipt)) = serde_json::from_value::<(super::HandoffSelectInput, super::HandoffSelectReceipt)>(value.clone()) {
                        if prev.draft_id == draft.id
                            && prev.selection == super::HandoffSelection::Confirm
                            && prev_receipt.task_id.is_none()
                            && prev_receipt.draft.is_some()
                        {
                            prev_receipt.draft = None;
                            *value = serde_json::json!([prev, prev_receipt]);
                        }
                    }
                }
                let pending_receipt = super::HandoffSelectReceipt {
                    draft: Some(ready.clone()),
                    task_id: None,
                    task_revision: None,
                    duplicate: false,
                };
                map.insert(key.to_owned(), serde_json::json!([input, pending_receipt]));
            }
            Ok(None)
        })?;
        if let Some(existing) = recorded {
            return Ok(TapOutcome::AlreadyRecorded(existing));
        }
        let outcome = match prep {
            crate::personal_worker::ResolvedHandoffPrep::AlreadyAdmitted(id) => Ok(id),
            crate::personal_worker::ResolvedHandoffPrep::AlreadyPrepared { asked, request_id, saved } => {
                self.finish_resolved_personal_handoff(assistant_id, &ready.source_event_id, &request_id, &asked, Some(saved), None)
            }
            crate::personal_worker::ResolvedHandoffPrep::Stage { asked, request_id, .. } => {
                self.finish_resolved_personal_handoff(assistant_id, &ready.source_event_id, &request_id, &asked, None, None)
            }
        };
        match outcome {
            Ok(id) => Ok(TapOutcome::Started(id)),
            Err(why) => {
                if let Some((key, input)) = receipt_record {
                    let rejected = super::HandoffSelectReceipt {
                        draft: None,
                        task_id: None,
                        task_revision: None,
                        duplicate: false,
                    };
                    let _ = self.change_assistant(assistant_id, |a| {
                        let settled_without_task = a
                            .events
                            .iter()
                            .find(|e| e.id == ready.source_event_id)
                            .is_none_or(|e| {
                                !matches!(
                                    e.state,
                                    crate::personal::EventState::Received
                                        | crate::personal::EventState::Processing
                                ) || self.reply_is_stopped(a, &ready.source_event_id)
                            });
                        if settled_without_task {
                            let records = a
                                .extra
                                .entry("handoffSelectReceipts")
                                .or_insert_with(|| serde_json::json!({}));
                            let map = records.as_object_mut().ok_or("Invalid selection receipts.")?;
                            let already_started = map.get(key).and_then(|saved| {
                                serde_json::from_value::<(
                                    super::HandoffSelectInput,
                                    super::HandoffSelectReceipt,
                                )>(saved.clone())
                                .ok()
                            }).is_some_and(|(_, existing)| existing.task_id.is_some());
                            if !already_started {
                                map.insert(key.to_owned(), serde_json::json!([input, rejected]));
                            }
                        }
                        Ok(())
                    });
                }
                self.offer_rejected_handoff(&assistant, draft, None)?;
                Err(why)
            }
        }
    }
}

pub(crate) enum TapOutcome {
    Cancelled,
    Started(String),
    AlreadyRecorded(super::HandoffSelectReceipt),
}
