//! Conversational handoff: the human's words decide who works and where.
//!
//! One `PendingHandoff` carries a job until it starts. Each turn fills what
//! the human said, then `settle` either starts it, asks one question in words,
//! or (when the human must confirm) shows a host-written plan with Start.
//! Model text never fills a slot once Alfred has read outside content, and the
//! plan is always written here from saved ids and names, never by the model.

use super::intent::{self, Named, ThreadPick};
use super::{HandoffSlot, PendingHandoff};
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
    /// A draft was saved (question or plan) or nothing starts; this is Alfred's reply.
    Reply(String),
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
    /// (project, thread id, title, participant ids)
    threads: Vec<(ProjectRef, String, String, Vec<String>)>,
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

    fn project_by_id(&self, workspace_id: &str) -> Option<ProjectRef> {
        self.projects.iter().find(|(p, _)| p.workspace_id == workspace_id).map(|(p, _)| p.clone())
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
        let (rooms, skipped_thread) = self.personal_rooms_and_skipped(assistant)?;
        let mut room_names = Vec::new();
        let mut threads = Vec::new();
        for room in rooms {
            for (id, name) in &room.workers {
                if !room_names.iter().any(|(i, _): &(String, String)| i == id) {
                    room_names.push((id.clone(), name.clone()));
                }
            }
            threads.push((room.project.clone(), room.thread.clone(), room.title.clone(), room.workers.iter().map(|(id, _)| id.clone()).collect()));
        }
        let agents = self.saved_handoff_profiles()?.into_iter()
            .filter(|p| crate::personal_worker::endpoint_refusal(assistant, p).is_none()).collect();
        Ok(Choices { projects, threads, agents, room_names, skipped_thread })
    }

    /// The verified human text behind `event_id`, or why it can't start work.
    fn handoff_human_text(assistant: &PersonalAssistant, event_id: &str) -> Result<(String, Option<String>), String> {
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
        self.resolve_handoff(assistant, event_id, proposal, seen_outside, false)
    }

    /// Alfred answered in words, but your message clearly asked for a job: it
    /// names an agent or asks for a new thread. Keep the half-set-up job so
    /// your next reply ("call it bug #4", "apex-deck") can finish it. Alfred
    /// never proposed it, so it always waits for Start. Returns the one
    /// question (or plan) to show instead of Alfred's reply, or None to keep
    /// his reply.
    pub(crate) fn hold_unproposed_handoff(&self, assistant: &PersonalAssistant, event_id: &str, seen_outside: bool) -> Result<Option<String>, String> {
        let Ok((text, _)) = Self::handoff_human_text(assistant, event_id) else { return Ok(None) };
        if !intent::requests_work(&text) {
            return Ok(None);
        }
        let choices = self.handoff_choices(assistant)?;
        let names_agent = !intent::named_workers(&text, &choices.agent_names(), false).is_empty();
        let new_thread = matches!(intent::thread_pick(&text, &[]), Some(ThreadPick::New { .. }));
        if !names_agent && !new_thread {
            return Ok(None);
        }
        match self.resolve_handoff(assistant, event_id, None, seen_outside, true)? {
            HandoffResolution::Reply(reply) => {
                let held = self.personal_get(&assistant.id)?.pending_handoffs.iter().any(|d| d.source_event_id == event_id);
                Ok(held.then_some(reply))
            }
            // Unreachable: a held job always waits for Start.
            HandoffResolution::Start { .. } => Ok(None),
        }
    }

    fn resolve_handoff(&self, assistant: &PersonalAssistant, event_id: &str, proposal: Option<Proposal>, seen_outside: bool, hold: bool) -> Result<HandoffResolution, String> {
        let (text, focused) = match Self::handoff_human_text(assistant, event_id) {
            Ok(found) => found,
            Err(why) => return Ok(HandoffResolution::Reply(format!("I didn't start anything. {why}"))),
        };
        if assistant.paused || assistant.archived_at.is_some() {
            return Ok(HandoffResolution::Reply("I didn't start anything: I'm paused.".into()));
        }
        let work = intent::requests_work(&text);
        if !work && (seen_outside || proposal.is_none() || intent::clearly_not_work(&text)) {
            return Ok(HandoffResolution::Reply("I didn't start anything. Tell me what to start, and who should do it.".into()));
        }
        // Alfred's own fields count only with no outside text in context, and
        // a request that wasn't clearly for work always waits for Start.
        let clean = proposal.filter(|_| !seen_outside);
        let mut confirm_required = seen_outside || !work || hold;
        let choices = self.handoff_choices(assistant)?;

        let named_thread = intent::thread_pick(&text, &choices.threads_in(None));
        let mut project = intent::project_pick(&text, &choices.project_names()).and_then(|id| choices.project_by_id(&id))
            .or_else(|| match &named_thread { Some(ThreadPick::Existing(id)) => choices.thread(id).map(|t| t.0.clone()), _ => None })
            .or_else(|| focused.as_deref().and_then(|id| choices.thread(id)).map(|t| t.0.clone()))
            // Alfred never picks the project: with several and none named, he asks.
            .or_else(|| (choices.projects.len() == 1).then(|| choices.projects[0].0.clone()));
        if project.as_ref().is_some_and(|p| self.checked_handoff_project(assistant, p).is_err()) {
            project = None;
        }

        let project_names = project.as_ref()
            .map(|p| choices.project_names().into_iter().filter(|n| n.id == p.workspace_id).collect::<Vec<_>>())
            .unwrap_or_default();
        let threads = choices.threads_in(project.as_ref());
        let model_title = clean.as_ref().and_then(|p| p.destination.as_ref()).and_then(|d| d.new_thread_title.clone()).filter(|t| !t.trim().is_empty());
        // No typed title, no "on X" and no clean model title: Alfred asks for one.
        let title = || intent::new_title_in(&text, &project_names).or_else(|| intent::topic_title(&text)).or_else(|| model_title.clone());
        let mut destination = match intent::thread_pick(&text, &threads).or(named_thread) {
            Some(ThreadPick::Existing(id)) if choices.thread(&id).is_some_and(|t| project.as_ref() == Some(&t.0)) =>
                Some(TaskDestination { thread_id: Some(id), workers: vec![], new_thread: false, new_thread_title: None }),
            Some(ThreadPick::New { title: typed }) =>
                Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: typed.and_then(|t| intent::trim_project_tail(&t, &project_names)).or_else(title) }),
            // With no outside text in context, Alfred's own thread choice stands,
            // unless he may want a new one only because he can't see the old one.
            // When a thread was left out, you may have meant that one: you confirm.
            _ => clean.as_ref().and_then(|p| p.destination.clone()).filter(|d| {
                (d.new_thread && !choices.may_hide_thread(project.as_ref())) || d.thread_id.as_ref().is_some_and(|id| threads.iter().any(|t| t.id == *id))
            }).map(|mut d| { if d.new_thread && d.new_thread_title.as_deref().is_none_or(|t| t.trim().is_empty()) { d.new_thread_title = title(); } confirm_required |= choices.skipped_thread; d }),
        };
        // A project with no threads yet can only take a new one.
        if destination.is_none() && project.is_some() && threads.is_empty() && !choices.skipped_thread {
            destination = Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: title() });
        }

        let mut workers = intent::named_workers(&text, &choices.agent_names(), false);
        if workers.is_empty() {
            if let Some(words) = clean.as_ref().and_then(|p| p.destination.as_ref()).map(|d| d.workers.clone()).filter(|w| !w.is_empty()) {
                let all = choices.agent_names().into_iter().map(|n| super::WorkerChoice { id: n.id, name: n.name }).collect::<Vec<_>>();
                workers = super::resolve_worker_words(&all, &words).unwrap_or_default();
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
            crate::assistant_delegation::human_handoff_mode(&text, proposed_mode)
        };
        let brief = clean.as_ref().map(|p| p.brief.trim().to_owned()).filter(|b| !b.is_empty() && b.len() <= 16_000).unwrap_or_else(|| text.clone());
        let at = crate::personal::now();
        let draft = PendingHandoff {
            id: format!("handoff-{event_id}"), revision: 1, source_event_id: event_id.into(), original_request: text.clone(),
            brief, mode, project, destination, missing: HandoffSlot::Project, plan: None, confirm_required,
            selection_event_ids: vec![], assistant_id: assistant.id.clone(), host_id: assistant.host_id.clone(),
            created_at_ms: at, updated_at_ms: at,
        };
        match self.settle_handoff(&choices, draft) {
            Settled::Start(draft) => {
                let sentence = Self::handoff_plan(&choices, &draft, true);
                Ok(HandoffResolution::Start {
                    project: draft.project.expect("settled project"), destination: draft.destination.expect("settled destination"),
                    brief: draft.brief, mode: draft.mode, sentence,
                })
            }
            Settled::Wait(draft, reply) => {
                self.change_assistant(&assistant.id, |a| {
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
            Settled::Refuse(why) => Ok(HandoffResolution::Reply(why)),
        }
    }

    /// One of several jobs Alfred proposed from one clean message, held to the
    /// same rules as a single job: you named its project (or there is only
    /// one), it uses only agents you named (when you named any), and every
    /// agent in its thread can run the mode. Returns the destination with ids.
    pub(crate) fn check_extra_delegation(&self, assistant: &PersonalAssistant, event_id: &str, project: &ProjectRef, brief: &str, destination: &TaskDestination, mode: TaskMode) -> Result<TaskDestination, String> {
        let (text, _) = Self::handoff_human_text(assistant, event_id)?;
        let choices = self.handoff_choices(assistant)?;
        let label = choices.project_label(project);
        let names = choices.project_names().into_iter().filter(|n| n.id == project.workspace_id).collect::<Vec<_>>();
        let only = choices.projects.len() == 1 && choices.projects[0].0 == *project;
        let thread_named = destination.thread_id.as_ref().is_some_and(|id| intent::thread_pick(&text, &choices.threads_in(Some(project))) == Some(ThreadPick::Existing(id.clone())));
        if !choices.projects.iter().any(|(p, _)| p == project) || !(only || thread_named || intent::project_pick(&text, &names).is_some()) {
            return Err(format!("you didn't name {label} for one of the jobs, so I didn't start it."));
        }
        // With a thread left out you may have meant that one, and there is no
        // plan to confirm here, so only a thread you asked for is used.
        let asked_for = || match &destination.thread_id {
            Some(id) => intent::names_thread(&text, &choices.threads_in(Some(project)), id),
            None => matches!(intent::thread_pick(&text, &[]), Some(ThreadPick::New { .. })),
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
        let asked = intent::named_workers(&text, &choices.agent_names(), false);
        if let Some(extra) = destination.workers.iter().find(|id| !asked.is_empty() && !asked.contains(id)) {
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
        let team = join_names(&destination.map(|d| d.workers.iter().map(|id| choices.name(id)).collect::<Vec<_>>()).unwrap_or_default(), "+");
        let project = draft.project.as_ref().map(|p| choices.project_label(p)).unwrap_or_default();
        let title = match destination {
            Some(d) if d.new_thread => d.new_thread_title.clone().unwrap_or_default(),
            Some(d) => d.thread_id.as_deref().and_then(|id| choices.thread(id)).map(|t| t.2.clone()).unwrap_or_default(),
            None => String::new(),
        };
        let place = if starting { format!("**{title}**") } else { title };
        let access = if draft.mode == TaskMode::ReadOnly { "read-only" } else { "can edit files" };
        let verb = match (starting, destination.is_some_and(|d| d.new_thread)) {
            (true, true) => "Starting",
            (true, false) => "Adding this to",
            (false, true) => "Start",
            (false, false) => "Add this to",
        };
        format!("{verb} {place} in {project} with {team} · {access}")
    }

    /// Decide the next step for a draft whose filled slots are already checked.
    fn settle_handoff(&self, choices: &Choices, mut draft: PendingHandoff) -> Settled {
        draft.plan = None;
        let Some(project) = draft.project.clone() else {
            draft.missing = HandoffSlot::Project;
            let labels = choices.projects.iter().map(|(_, l)| l.clone()).take(4).collect::<Vec<_>>();
            if labels.is_empty() {
                return Settled::Refuse("I haven’t started yet. Assign me a project in my settings on your computer, then ask again.".into());
            }
            return Settled::Wait(draft, format!("Which project: {}?", join_names(&labels, "or")));
        };
        let label = choices.project_label(&project);
        let project_names = choices.project_names().into_iter().filter(|n| n.id == project.workspace_id).collect::<Vec<_>>();
        let threads = choices.threads_in(Some(&project));
        // A project with no threads yet can only take a new one; agents named so far come along.
        if threads.is_empty() && !choices.skipped_thread && draft.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none()) {
            let workers = draft.destination.take().map(|d| d.workers).unwrap_or_default();
            draft.destination = Some(TaskDestination { thread_id: None, workers, new_thread: true, new_thread_title: intent::new_title_in(&draft.original_request, &project_names).or_else(|| intent::topic_title(&draft.original_request)) });
        }
        let Some(mut destination) = draft.destination.clone().filter(|d| d.new_thread || d.thread_id.is_some()) else {
            draft.missing = HandoffSlot::Thread;
            if threads.is_empty() { return Settled::Wait(draft, choices.ask_where(&project)); }
            let recent = threads.iter().rev().take(2).map(|t| t.name.clone()).collect::<Vec<_>>();
            return Settled::Wait(draft, format!("New thread, or add it to {}?", join_names(&recent, "or")));
        };

        if destination.new_thread {
            destination.new_thread_title = destination.new_thread_title.as_deref().and_then(|t| intent::trim_project_tail(t, &project_names));
        }
        if destination.new_thread && destination.new_thread_title.as_deref().is_none_or(|t| t.trim().is_empty()) {
            draft.destination = Some(destination);
            draft.missing = HandoffSlot::Thread;
            return Settled::Wait(draft, "What should I call the new thread?".into());
        }
        // Existing thread: the job runs with that thread's participants.
        let room = destination.thread_id.as_deref().and_then(|id| choices.thread(id)).cloned();
        // An agent you named that can't come along is said out loud, and the
        // rest waits for Start instead of starting without them.
        let mut excluded = String::new();
        if let Some((_, _, title, members)) = &room {
            let outsiders = destination.workers.iter().filter(|id| !members.contains(id)).map(|id| choices.name(id)).collect::<Vec<_>>();
            destination.workers.retain(|id| members.contains(id));
            let eligible = members.iter().filter(|id| choices.profile(id).is_none_or(crate::assistant_service::task_worker_eligible)).cloned().collect::<Vec<_>>();
            if destination.workers.is_empty() && outsiders.is_empty() && eligible.len() == 1 {
                destination.workers = eligible.clone();
            }
            if !outsiders.is_empty() && !destination.workers.is_empty() {
                excluded = format!("{} isn't in {title}", join_names(&outsiders, "and"));
                draft.confirm_required = true;
            }
            if destination.workers.is_empty() {
                draft.destination = Some(destination);
                draft.missing = HandoffSlot::Workers;
                let names = eligible.iter().map(|id| choices.name(id)).collect::<Vec<_>>();
                let lead = if outsiders.is_empty() { String::new() } else { format!("{} isn't in {title}. ", join_names(&outsiders, "and")) };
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
            let mut names = choices.agents.iter().filter(|p| draft.mode == TaskMode::ReadOnly || crate::assistant_isolation::isolated_capable(p))
                .map(|p| p.display_name.clone()).take(4).collect::<Vec<_>>();
            if names.is_empty() {
                names = choices.agents.iter().map(|p| p.display_name.clone()).take(4).collect();
            }
            if names.is_empty() {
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
                let able = destination.workers.iter().filter(|id| !blocked.contains(id) && choices.profile(id).is_some_and(crate::assistant_isolation::isolated_capable)).cloned().collect::<Vec<_>>();
                let suggestion = if able.is_empty() {
                    choices.agents.iter().find(|p| crate::assistant_isolation::isolated_capable(p)).map(|p| vec![p.id.to_string()]).unwrap_or_default()
                } else { able };
                if suggestion.is_empty() {
                    return Settled::Refuse(format!("I didn't start anything: {blocked_names} can't work in a separate copy of {label}, and none of your other agents can either."));
                }
                let names = join_names(&suggestion.iter().map(|id| choices.name(id)).collect::<Vec<_>>(), "+");
                let ask = match &room {
                    Some((_, _, title, _)) => {
                        destination = TaskDestination { thread_id: None, workers: suggestion, new_thread: true, new_thread_title: Some(title.clone()) };
                        format!("{blocked_names} in {title} can't work in a separate copy of {label}. Start a new thread with {names} instead?")
                    }
                    None => {
                        destination.workers = suggestion;
                        format!("{blocked_names} can't work in a separate copy of {label}. Use {names} instead?")
                    }
                };
                draft.destination = Some(destination);
                draft.confirm_required = true;
                draft.missing = HandoffSlot::Confirm;
                draft.plan = Some(Self::handoff_plan(choices, &draft, false));
                return Settled::Wait(draft, ask);
            }
        }

        draft.destination = Some(destination);
        if draft.confirm_required {
            draft.missing = HandoffSlot::Confirm;
            let plan = Self::handoff_plan(choices, &draft, false);
            draft.plan = Some(plan.clone());
            let lead = if excluded.is_empty() { String::new() } else { format!("{excluded}. ") };
            return Settled::Wait(draft, format!("{lead}{plan}. To start, say go."));
        }
        Settled::Start(draft)
    }

    /// A reply while a draft is open. `Some(reply)` when it was about the
    /// draft; `None` hands the message to Alfred (the caller decides whether
    /// to set the draft aside first).
    pub(crate) fn personal_handoff_follow_up(self: &std::sync::Arc<Self>, assistant: &PersonalAssistant, event_id: &str, text: &str) -> Result<Option<String>, String> {
        let [draft] = assistant.pending_handoffs.as_slice() else { return Ok(None) };
        let choices = self.handoff_choices(assistant)?;
        if draft.missing == HandoffSlot::Confirm && intent::confirms(text) {
            return match self.recheck_confirmed(&assistant.id, &choices, draft)? {
                Ok(ready) => self.start_handoff_draft(assistant, &choices, ready).map(Some),
                Err(why) => Ok(Some(why)),
            };
        }
        let mut next = draft.clone();
        let mut changed = false;
        if let Some(project) = intent::project_pick(text, &choices.project_names())
            .or_else(|| (draft.missing == HandoffSlot::Project).then(|| intent::bare_choice(text, &choices.project_names())).flatten())
            .and_then(|id| choices.project_by_id(&id)).filter(|p| next.project.as_ref() != Some(p)) {
            next.project = Some(project);
            // A thread from another project no longer applies; the agents you named still do.
            next.destination = next.destination.map(|d| if d.new_thread { TaskDestination { thread_id: None, ..d } }
                else { TaskDestination { thread_id: None, workers: d.workers, new_thread: false, new_thread_title: None } });
            changed = true;
        }
        let threads = choices.threads_in(next.project.as_ref());
        let pick = intent::thread_pick(text, &threads)
            .or_else(|| (draft.missing == HandoffSlot::Thread).then(|| intent::bare_choice(text, &threads).map(ThreadPick::Existing)).flatten());
        let workers_now = next.destination.as_ref().map(|d| d.workers.clone()).unwrap_or_default();
        match pick {
            Some(ThreadPick::Existing(id)) => {
                next.destination = Some(TaskDestination { thread_id: Some(id), workers: workers_now.clone(), new_thread: false, new_thread_title: None });
                changed = true;
            }
            Some(ThreadPick::New { title }) => {
                let title = title.or_else(|| next.destination.as_ref().and_then(|d| d.new_thread_title.clone()))
                    .or_else(|| intent::topic_title(&next.original_request));
                next.destination = Some(TaskDestination { thread_id: None, workers: workers_now.clone(), new_thread: true, new_thread_title: title });
                changed = true;
            }
            None => {}
        }
        // "no file changes" in a follow-up can only lower access.
        let capped = crate::assistant_delegation::human_handoff_mode(text, next.mode);
        if capped != next.mode {
            next.mode = capped;
            changed = true;
        }
        let bare = matches!(draft.missing, HandoffSlot::Workers | HandoffSlot::Confirm);
        let named = intent::named_workers(text, &choices.agent_names(), bare);
        if !named.is_empty() {
            let destination = next.destination.get_or_insert(TaskDestination { thread_id: None, workers: vec![], new_thread: false, new_thread_title: None });
            destination.workers = named;
            changed = true;
        }
        // "What should I call it?" accepts a bare name ("bug #4"), but never a
        // yes, an agent change or a new request.
        let naming = draft.missing == HandoffSlot::Thread && draft.destination.as_ref().is_some_and(|d| d.new_thread && d.new_thread_title.is_none());
        if naming && !changed && !intent::clearly_not_work(text) && !intent::requests_work(text) && !intent::confirms(text)
            && text.trim().chars().count() <= 100 && !text.contains('\n') {
            if let Some(destination) = next.destination.as_mut() {
                destination.new_thread_title = Some(text.trim().trim_end_matches(['.', '!']).trim_matches(['"', '\'', '“', '”']).to_owned());
                changed = true;
            }
        }
        if !changed {
            return Ok(None);
        }
        next.revision += 1;
        next.updated_at_ms = crate::personal::now();
        next.selection_event_ids.push(format!("reply:{event_id}"));
        match self.settle_handoff(&choices, next) {
            Settled::Start(ready) => self.start_handoff_draft(assistant, &choices, ready).map(Some),
            Settled::Wait(ready, reply) => {
                self.replace_handoff_draft(&assistant.id, draft, Some(ready))?;
                Ok(Some(reply))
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
    fn start_handoff_draft(self: &std::sync::Arc<Self>, assistant: &PersonalAssistant, choices: &Choices, draft: PendingHandoff) -> Result<String, String> {
        let original = assistant.pending_handoffs.iter().find(|d| d.id == draft.id).cloned().ok_or("That handoff was cancelled or replaced.")?;
        let waiting = self.assistant_tasks.list(None).map_err(|e| e.to_string())?.into_iter()
            .filter(|t| t.lineage.as_ref().is_some_and(|l| l.assistant.assistant_id == assistant.id && l.assistant.host_id == assistant.host_id))
            .filter(|t| !matches!(t.status, crate::assistant_tasks::TaskStatus::Done | crate::assistant_tasks::TaskStatus::Cancelled | crate::assistant_tasks::TaskStatus::Failed | crate::assistant_tasks::TaskStatus::Interrupted))
            .find_map(|t| self.personal_handoff_question_impl(&assistant.id, &t.id).ok().flatten());
        if let Some(question) = waiting.filter(|_| original.missing == HandoffSlot::Confirm && draft.revision == original.revision) {
            return Ok(format!("{} is also waiting for you. Answer the worker in the original project first, then ask me to check this plan again.", question.worker_name));
        }
        let (Some(project), Some(destination)) = (draft.project.clone(), draft.destination.clone()) else { return Err("That handoff isn't ready yet.".into()) };
        let sentence = Self::handoff_plan(choices, &draft, true);
        self.replace_handoff_draft(&assistant.id, &original, None)?;
        match self.commit_resolved_personal_handoff(&assistant.id, &draft.source_event_id, draft.brief.clone(), project, destination, draft.mode, sentence) {
            Ok(_) => Ok(String::new()),
            Err(why) => Ok(format!("I couldn't start it: {why}")),
        }
    }

    /// Re-check a plan the human just confirmed (tap or "yes"): an agent,
    /// thread or project may have changed since it was shown. The inner `Err`
    /// is the reply to give when it changed or can no longer start.
    fn recheck_confirmed(&self, assistant_id: &str, choices: &Choices, draft: &PendingHandoff) -> Result<Result<PendingHandoff, String>, String> {
        let ready = match self.settle_handoff(choices, draft.clone()) {
            Settled::Start(ready) | Settled::Wait(ready, _) => ready,
            Settled::Refuse(why) => {
                self.replace_handoff_draft(assistant_id, draft, None)?;
                return Ok(Err(why));
            }
        };
        if ready.missing != HandoffSlot::Confirm || ready.destination != draft.destination || ready.project != draft.project || ready.mode != draft.mode {
            self.replace_handoff_draft(assistant_id, draft, Some(PendingHandoff { revision: draft.revision + 1, ..ready }))?;
            return Ok(Err("Something changed since that plan was shown. Look at the newest plan.".into()));
        }
        Ok(Ok(draft.clone()))
    }

    /// A tap on Start or Cancel from the app. Returns the started task id.
    pub(crate) fn personal_handoff_tap(self: &std::sync::Arc<Self>, assistant_id: &str, draft_id: &str, expected_revision: u64, start: bool) -> Result<Option<String>, String> {
        let assistant = self.personal_get(assistant_id)?;
        let draft = assistant.pending_handoffs.iter().find(|d| d.id == draft_id && d.assistant_id == assistant.id && d.host_id == assistant.host_id)
            .cloned().ok_or("That handoff was cancelled or replaced.")?;
        if draft.revision != expected_revision { return Err("That handoff changed. Look at the newest plan.".into()) }
        if !start {
            self.replace_handoff_draft(assistant_id, &draft, None)?;
            return Ok(None);
        }
        if draft.missing != HandoffSlot::Confirm { return Err("That handoff still needs an answer in the chat.".into()) }
        let choices = self.handoff_choices(&assistant)?;
        self.recheck_confirmed(assistant_id, &choices, &draft)??;
        let (Some(project), Some(destination)) = (draft.project.clone(), draft.destination.clone()) else { return Err("That handoff isn't ready yet.".into()) };
        let sentence = Self::handoff_plan(&choices, &draft, true);
        self.replace_handoff_draft(assistant_id, &draft, None)?;
        self.commit_resolved_personal_handoff(assistant_id, &draft.source_event_id, draft.brief.clone(), project, destination, draft.mode, sentence).map(Some)
    }
}
