//! Conversational handoff: the human's words decide who works and where.
//!
//! One `PendingHandoff` carries a job until it starts. Each turn fills what
//! the human said, then `settle` either starts it, asks one question in words,
//! or (when the human must confirm) shows a host-written plan with Start.
//! Model text never fills a slot once Alfred has read outside content, and the
//! plan is always written here from saved ids and names, never by the model.

use super::intent::{self, MachineCandidate, MachineChoice, Named, ThreadPick};
use super::{HandoffSlot, PendingHandoff};
use crate::assistant_tasks::{TaskDestination, TaskMode};
use crate::personal::{EventSource, PersonalAssistant};
use crate::personal_remote::{HandoffOutcome, RemoteAgentInfo};
use crate::personal_workspace::ProjectRef;

/// Composite project key (`host_id\0workspace_id`) so the same workspace id on
/// two different machines never collides.
fn project_key(project: &ProjectRef) -> String {
    format!("{}\0{}", project.host_id, project.workspace_id)
}

/// What Alfred proposed, used only when no outside text was in his context.
pub(crate) struct Proposal {
    pub destination: Option<TaskDestination>,
    pub brief: String,
    pub mode: TaskMode,
}

#[derive(Debug)]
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
    /// Alfred's own host id. Projects with another `host_id` are remote.
    host_id: String,
    /// Linked machines with thread links on Alfred's host.
    machines: Vec<MachineCandidate>,
    projects: Vec<(ProjectRef, String)>,
    /// (project, thread id, title, participant ids)
    threads: Vec<(ProjectRef, String, String, Vec<String>)>,
    /// Saved agents a local personal job may use: id, current name, profile.
    agents: Vec<apex_core::ParticipantConfig>,
    /// Host-scoped agents advertised by each remote project.
    remote_agents: Vec<(ProjectRef, Vec<RemoteAgentInfo>)>,
    /// Host-scoped thread participants (with isolated capability) advertised by remote machines.
    remote_thread_workers: Vec<(ProjectRef, String, Vec<RemoteAgentInfo>)>,
    /// Room participant names for ids that aren't saved agents.
    room_names: Vec<(String, String)>,
    /// A saved thread couldn't be verified, so it isn't in `threads`.
    skipped_thread: bool,
}

impl Choices {
    fn is_remote(&self, project: &ProjectRef) -> bool {
        project.host_id != self.host_id
    }

    fn machine_name(&self, host_id: &str) -> String {
        if host_id == self.host_id {
            return "this machine".into();
        }
        self.machines
            .iter()
            .find(|m| m.host_id == host_id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| host_id.to_owned())
    }

    /// No thread is listed for `project`, but one that was left out may be in it.
    fn may_hide_thread(&self, project: Option<&ProjectRef>) -> bool {
        if project.is_some_and(|p| self.is_remote(p)) {
            return false;
        }
        self.skipped_thread && self.threads_in(project).is_empty()
    }

    fn ask_where(&self, project: &ProjectRef) -> String {
        format!("Where should this go in {}? I can't open one of your saved threads, so I can't add it there. Say \"new thread\" to start one.", self.project_label(project))
    }

    fn name(&self, id: &str) -> String {
        self.agents.iter().find(|p| p.id.as_str() == id).map(|p| p.display_name.clone())
            .or_else(|| {
                self.remote_agents
                    .iter()
                    .flat_map(|(_, agents)| agents.iter())
                    .find(|a| a.id == id)
                    .map(|a| a.name.clone())
            })
            .or_else(|| self.room_names.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()))
            .unwrap_or_else(|| id.to_owned())
    }

    fn name_in(&self, project: Option<&ProjectRef>, id: &str) -> String {
        if let Some(p) = project.filter(|p| self.is_remote(p)) {
            if let Some(found) = self
                .remote_agents_for(p)
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.name.clone())
            {
                return found;
            }
            if let Some(found) = self
                .remote_thread_workers
                .iter()
                .filter(|(rp, _, _)| rp == p)
                .flat_map(|(_, _, workers)| workers.iter())
                .find(|a| a.id == id)
                .map(|a| a.name.clone())
            {
                return found;
            }
        }
        self.name(id)
    }

    fn project_label(&self, project: &ProjectRef) -> String {
        self.projects
            .iter()
            .find(|(p, _)| p == project)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| {
                if self.is_remote(project) {
                    project.workspace_id.clone()
                } else {
                    project.cwd.clone()
                }
            })
    }

    /// Project names keyed by composite `(host_id, workspace_id)`.
    /// Never calls `Path::file_name` on a remote project path!
    fn project_names_for(&self, host_filter: Option<&str>) -> Vec<Named> {
        let mut out = Vec::new();
        for (project, label) in &self.projects {
            if host_filter.is_some_and(|h| project.host_id != h) {
                continue;
            }
            let key = project_key(project);
            out.push(Named { id: key.clone(), name: label.clone() });
            if !self.is_remote(project) {
                let folder = std::path::Path::new(&project.cwd)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !folder.is_empty() && !folder.eq_ignore_ascii_case(label) {
                    out.push(Named { id: key, name: folder });
                }
            }
        }
        out
    }

    fn project_names(&self) -> Vec<Named> {
        self.project_names_for(None)
    }

    fn project_by_key(&self, key: &str) -> Option<ProjectRef> {
        self.projects
            .iter()
            .find(|(p, _)| project_key(p) == key)
            .map(|(p, _)| p.clone())
    }

    fn remote_agents_for(&self, project: &ProjectRef) -> &[RemoteAgentInfo] {
        self.remote_agents
            .iter()
            .find(|(p, _)| p == project)
            .map(|(_, agents)| agents.as_slice())
            .unwrap_or(&[])
    }

    fn remote_thread_workers_for(&self, project: &ProjectRef, thread_id: &str) -> Option<&[RemoteAgentInfo]> {
        self.remote_thread_workers
            .iter()
            .find(|(p, t, _)| p == project && t == thread_id)
            .map(|(_, _, workers)| workers.as_slice())
    }

    fn threads_in(&self, project: Option<&ProjectRef>) -> Vec<Named> {
        self.threads.iter().filter(|(p, ..)| project.is_none_or(|want| want == p))
            .map(|(_, id, title, _)| Named { id: id.clone(), name: title.clone() }).collect()
    }

    fn threads_on_host(&self, host_filter: Option<&str>) -> Vec<Named> {
        self.threads
            .iter()
            .filter(|(p, ..)| host_filter.is_none_or(|h| p.host_id == h))
            .map(|(_, id, title, _)| Named { id: id.clone(), name: title.clone() })
            .collect()
    }

    fn thread(&self, id: &str) -> Option<&(ProjectRef, String, String, Vec<String>)> {
        self.threads.iter().find(|(_, thread, ..)| thread == id)
    }

    fn thread_in(&self, project: &ProjectRef, id: &str) -> Option<&(ProjectRef, String, String, Vec<String>)> {
        self.threads.iter().find(|(p, thread, ..)| p == project && thread == id)
    }

    /// Agents the human could name for `project` (host-scoped when known).
    fn agent_names_for(&self, project: Option<&ProjectRef>) -> Vec<Named> {
        if let Some(p) = project.filter(|p| self.is_remote(p)) {
            let mut out = self
                .remote_agents_for(p)
                .iter()
                .map(|a| Named { id: a.id.clone(), name: a.name.clone() })
                .collect::<Vec<_>>();
            for (rp, _, workers) in &self.remote_thread_workers {
                if rp == p {
                    for w in workers {
                        if !out.iter().any(|n| n.id == w.id) {
                            out.push(Named { id: w.id.clone(), name: w.name.clone() });
                        }
                    }
                }
            }
            return out;
        }
        let mut out = self.agents.iter().map(|p| Named { id: p.id.to_string(), name: p.display_name.clone() }).collect::<Vec<_>>();
        for (id, name) in &self.room_names {
            if !out.iter().any(|n| n.id == *id) {
                out.push(Named { id: id.clone(), name: name.clone() });
            }
        }
        if project.is_none() {
            for (_, agents) in &self.remote_agents {
                for a in agents {
                    if !out.iter().any(|n| n.id == a.id) {
                        out.push(Named { id: a.id.clone(), name: a.name.clone() });
                    }
                }
            }
            for (_, _, workers) in &self.remote_thread_workers {
                for w in workers {
                    if !out.iter().any(|n| n.id == w.id) {
                        out.push(Named { id: w.id.clone(), name: w.name.clone() });
                    }
                }
            }
        }
        out
    }

    fn agent_names(&self) -> Vec<Named> {
        self.agent_names_for(None)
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

fn machine_phrase(name: &str) -> String {
    if name.eq_ignore_ascii_case("this machine") || name.to_ascii_lowercase().starts_with("the ") {
        name.to_owned()
    } else {
        format!("the {name}")
    }
}

fn ask_on_which_machine(names: &[String]) -> String {
    let phrases: Vec<String> = names.iter().map(|n| machine_phrase(n)).collect();
    format!("On {}?", join_names(&phrases, "or"))
}

impl crate::Host {
    fn handoff_choices(&self, assistant: &PersonalAssistant) -> Result<Choices, String> {
        let mut projects = assistant
            .projects
            .iter()
            .filter(|b| self.checked_handoff_project(assistant, &b.project).is_ok())
            .map(|b| (b.project.clone(), self.delegation_project(&b.project)))
            .collect::<Vec<_>>();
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
        let mut machines = Vec::new();
        let mut remote_agents = Vec::new();
        let mut remote_thread_workers = Vec::new();
        for link in &assistant.machines {
            if link.link_id.as_deref().is_some_and(crate::personal_remote::is_valid_link_id) {
                machines.push(MachineCandidate {
                    host_id: link.host_id.clone(),
                    name: link.name.clone(),
                    os: link.os.clone(),
                });
                for rp in &link.projects {
                    if !crate::personal_remote::is_valid_remote_absolute_path(&rp.cwd) {
                        continue;
                    }
                    let project = ProjectRef {
                        host_id: link.host_id.clone(),
                        workspace_id: rp.workspace_id.clone(),
                        cwd: rp.cwd.clone(),
                    };
                    let label = if rp.name.trim().is_empty() {
                        rp.workspace_id.clone()
                    } else {
                        rp.name.trim().to_owned()
                    };
                    projects.push((project.clone(), label));
                    for rt in &rp.threads {
                        let member_ids = rt.workers.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
                        threads.push((project.clone(), rt.id.clone(), rt.title.clone(), member_ids));
                        remote_thread_workers.push((project.clone(), rt.id.clone(), rt.workers.clone()));
                    }
                    remote_agents.push((project, rp.agents.clone()));
                }
            }
        }
        let agents = self.saved_handoff_profiles()?.into_iter()
            .filter(|p| crate::personal_worker::endpoint_refusal(assistant, p).is_none()).collect();
        Ok(Choices {
            host_id: assistant.host_id.clone(),
            machines,
            projects,
            threads,
            agents,
            remote_agents,
            remote_thread_workers,
            room_names,
            skipped_thread,
        })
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

        // Resolve the person's machine choice against ALL candidates BEFORE
        // admitting any job.
        let mut machine_choice = intent::machine_pick(&text, &choices.machines);
        let wants_local = !choices.machines.is_empty() && intent::picks_local_machine(&text, false);
        // The project you named decides, wherever it is. "Windows" or "Mac" beside it may
        // only be what the work is about, and never sends the job to another project.
        let named: Vec<ProjectRef> = intent::project_picks(&text, &choices.project_names())
            .iter()
            .filter_map(|key| choices.project_by_key(key))
            .collect();
        let named_on = |host: &str| named.iter().any(|p| p.host_id == host);
        if !wants_local && intent::machine_cue_is_loose(&text, &choices.machines) {
            let keep = match &machine_choice {
                MachineChoice::One(host) => named_on(host),
                _ => named.len() != 1,
            };
            if !keep {
                machine_choice = MachineChoice::None;
            }
        }
        // "Not on Studio Mac" says where not to work. He asks instead of guessing from the rest.
        let left_out = intent::leaves_out_a_machine(&text, &choices.machines);
        let asked_for = match (&machine_choice, wants_local) {
            _ if left_out => None,
            (MachineChoice::One(host), false) => Some(host.as_str()),
            (MachineChoice::None, true) => Some(choices.host_id.as_str()),
            _ => None,
        };
        if let (Some(host), Some(project)) = (asked_for.filter(|host| !named_on(host)), named.first()) {
            return Ok(HandoffResolution::Reply(format!(
                "I didn't start anything: {} is on {}, not {}. Tell me which project and computer you want.",
                choices.project_label(project),
                choices.machine_name(&project.host_id),
                choices.machine_name(host),
            )));
        }
        let mut ambiguity_question: Option<String> = None;
        let host_filter: Option<&str> = match (&machine_choice, wants_local) {
            _ if left_out => {
                ambiguity_question = Some("Which computer should I use?".into());
                None
            }
            (MachineChoice::Ambiguous(names), false) => {
                ambiguity_question = Some(ask_on_which_machine(names));
                None
            }
            (MachineChoice::Ambiguous(names), true) => {
                let mut all = vec![choices.machine_name(&choices.host_id)];
                all.extend(names.iter().cloned());
                ambiguity_question = Some(ask_on_which_machine(&all));
                None
            }
            (MachineChoice::One(host_id), true) => {
                let names = vec![
                    choices.machine_name(&choices.host_id),
                    choices.machine_name(host_id),
                ];
                ambiguity_question = Some(ask_on_which_machine(&names));
                None
            }
            (MachineChoice::One(host_id), false) => Some(host_id.as_str()),
            (MachineChoice::None, true) => Some(choices.host_id.as_str()),
            (MachineChoice::None, false) => None,
        };
        if let Some(host_id) = host_filter {
            if !choices.projects.iter().any(|(p, _)| p.host_id == host_id) {
                return Ok(HandoffResolution::Reply(format!(
                    "I didn't start anything: no projects are enabled on {} yet.",
                    choices.machine_name(host_id)
                )));
            }
        }

        let candidate_projects: Vec<&(ProjectRef, String)> = choices
            .projects
            .iter()
            .filter(|(p, _)| host_filter.is_none_or(|h| p.host_id == h))
            .collect();
        let candidate_project_names = choices.project_names_for(host_filter);
        let picked_keys = if ambiguity_question.is_some() {
            Vec::new()
        } else {
            intent::project_picks(&text, &candidate_project_names)
        };
        let named_thread = if ambiguity_question.is_some() {
            None
        } else {
            intent::thread_pick(&text, &choices.threads_on_host(host_filter))
        };
        let mut project = if ambiguity_question.is_some() {
            None
        } else if picked_keys.len() > 1 {
            let matched: Vec<ProjectRef> = picked_keys
                .iter()
                .filter_map(|k| choices.project_by_key(k))
                .collect();
            let mut host_names = Vec::new();
            for p in &matched {
                let m = choices.machine_name(&p.host_id);
                if !host_names.contains(&m) {
                    host_names.push(m);
                }
            }
            if host_names.len() > 1 {
                ambiguity_question = Some(ask_on_which_machine(&host_names));
            }
            None
        } else {
            picked_keys
                .first()
                .and_then(|key| choices.project_by_key(key))
                .or_else(|| match &named_thread {
                    Some(ThreadPick::Existing(id)) => {
                        let matching: Vec<_> = choices
                            .threads
                            .iter()
                            .filter(|(p, tid, ..)| tid == id && host_filter.is_none_or(|h| p.host_id == h))
                            .collect();
                        (matching.len() == 1).then(|| matching[0].0.clone())
                    }
                    _ => None,
                })
                .or_else(|| {
                    focused
                        .as_deref()
                        .and_then(|id| choices.thread(id))
                        .filter(|(p, ..)| host_filter.is_none_or(|h| p.host_id == h))
                        .map(|t| t.0.clone())
                })
                // Alfred never picks the project: with several and none named, he asks.
                .or_else(|| (candidate_projects.len() == 1).then(|| candidate_projects[0].0.clone()))
        };
        if project.as_ref().is_some_and(|p| self.checked_handoff_project(assistant, p).is_err()) {
            project = None;
        }

        let project_names = project.as_ref()
            .map(|p| {
                let key = project_key(p);
                choices.project_names().into_iter().filter(|n| n.id == key).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let threads = choices.threads_in(project.as_ref());
        let model_title = clean.as_ref().and_then(|p| p.destination.as_ref()).and_then(|d| d.new_thread_title.clone()).filter(|t| !t.trim().is_empty());
        // No typed title, no "on X" and no clean model title: Alfred asks for one.
        let title = || intent::new_title_in(&text, &project_names).or_else(|| intent::topic_title(&text)).or_else(|| model_title.clone());
        let mut destination = match intent::thread_pick(&text, &threads).or(named_thread) {
            Some(ThreadPick::Existing(id)) if project.as_ref().is_some_and(|p| choices.thread_in(p, &id).is_some()) =>
                Some(TaskDestination { thread_id: Some(id), workers: vec![], new_thread: false, new_thread_title: None }),
            Some(ThreadPick::New { title: typed }) =>
                Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: typed.and_then(|t| intent::trim_project_tail(&t, &project_names)).or_else(title) }),
            // With no outside text in context, Alfred's own thread choice stands,
            // unless he may want a new one only because he can't see the old one.
            // When a thread was left out, you may have meant that one: you confirm.
            _ => clean.as_ref().and_then(|p| p.destination.clone()).filter(|d| {
                (d.new_thread && !choices.may_hide_thread(project.as_ref())) || d.thread_id.as_ref().is_some_and(|id| threads.iter().any(|t| t.id == *id))
            }).map(|mut d| { if d.new_thread && d.new_thread_title.as_deref().is_none_or(|t| t.trim().is_empty()) { d.new_thread_title = title(); } confirm_required |= choices.skipped_thread && !project.as_ref().is_some_and(|p| choices.is_remote(p)); d }),
        };
        // A project with no threads yet can only take a new one.
        if destination.is_none() && project.is_some() && threads.is_empty() && !choices.may_hide_thread(project.as_ref()) {
            destination = Some(TaskDestination { thread_id: None, workers: vec![], new_thread: true, new_thread_title: title() });
        }

        let agent_pool = choices.agent_names_for(project.as_ref());
        let mut workers = intent::named_workers(&text, &agent_pool, false);
        if workers.is_empty() {
            if let Some(words) = clean.as_ref().and_then(|p| p.destination.as_ref()).map(|d| d.workers.clone()).filter(|w| !w.is_empty()) {
                let all = agent_pool.into_iter().map(|n| super::WorkerChoice { id: n.id, name: n.name }).collect::<Vec<_>>();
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
        if let Some(question) = ambiguity_question {
            self.change_assistant(&assistant.id, |a| {
                if a.archived_at.is_some() || !a.events.iter().any(|e| e.id == event_id && matches!(e.state, crate::personal::EventState::Received | crate::personal::EventState::Processing)) {
                    return Err("The original reply is no longer active.".into());
                }
                a.pending_handoffs.retain(|d| d.source_event_id == event_id);
                if !a.pending_handoffs.iter().any(|d| d.id == draft.id) {
                    a.pending_handoffs.push(draft.clone());
                }
                Ok(())
            })?;
            return Ok(HandoffResolution::Reply(question));
        }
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

    /// Pre-check a multi-delegation batch against ALL candidate projects and
    /// machines BEFORE admitting any one job (Correction 7).
    pub(crate) fn check_multi_delegation_machine_choice(
        &self,
        assistant: &PersonalAssistant,
        event_id: &str,
        projects: &[ProjectRef],
    ) -> Result<(), String> {
        let (text, _) = Self::handoff_human_text(assistant, event_id)?;
        let choices = self.handoff_choices(assistant)?;
        if choices.machines.is_empty() {
            return Ok(());
        }
        for project in projects {
            if !choices.projects.iter().any(|(p, _)| p == project) {
                let label = choices.project_label(project);
                return Err(format!(
                    "I didn't start anything: {label} isn't an enabled project on {}.",
                    choices.machine_name(&project.host_id)
                ));
            }
        }
        if intent::leaves_out_a_machine(&text, &choices.machines) {
            return Err("I didn't start anything: you named a computer to leave out. Tell me which computer each job should run on.".into());
        }
        let distinct_targets: std::collections::BTreeSet<&str> =
            projects.iter().map(|p| p.host_id.as_str()).collect();
        let wants_local = intent::picks_local_machine(&text, false);
        match intent::machine_pick(&text, &choices.machines) {
            MachineChoice::Ambiguous(names) => {
                // Only ambiguous if the batch doesn't explicitly disambiguate every target host
                // (e.g., two different machines named explicitly like "on PC and on MacBook").
                let named_distinct = distinct_targets.iter().all(|host_id| {
                    intent::host_explicitly_named(
                        &text,
                        host_id,
                        &choices.host_id,
                        &choices.machines,
                    )
                });
                if !named_distinct || distinct_targets.len() < 2 {
                    let mut all = if wants_local {
                        vec![choices.machine_name(&choices.host_id)]
                    } else {
                        Vec::new()
                    };
                    all.extend(names);
                    return Err(ask_on_which_machine(&all));
                }
            }
            MachineChoice::One(chosen_host) => {
                for project in projects {
                    if project.host_id != chosen_host {
                        let allowed_local = wants_local && project.host_id == choices.host_id;
                        if !allowed_local {
                            return Err(format!(
                                "You asked for {}, not {}.",
                                choices.machine_name(&chosen_host),
                                choices.machine_name(&project.host_id)
                            ));
                        }
                    }
                }
            }
            MachineChoice::None => {
                if wants_local {
                    for project in projects {
                        if project.host_id != choices.host_id {
                            return Err(format!(
                                "You asked for {}, not {}.",
                                choices.machine_name(&choices.host_id),
                                choices.machine_name(&project.host_id)
                            ));
                        }
                    }
                }
            }
        }
        // Check every project in the batch for cross-machine name collisions:
        // if a named project exists on multiple machines, each targeted machine
        // (including this server) must be explicitly named in the message.
        for project in projects {
            let label = choices.project_label(project);
            let same_name_hosts: Vec<String> = choices
                .projects
                .iter()
                .filter(|(_, l)| l.eq_ignore_ascii_case(&label))
                .map(|(p, _)| p.host_id.clone())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            if same_name_hosts.len() > 1 {
                let target_named = intent::host_explicitly_named(
                    &text,
                    &project.host_id,
                    &choices.host_id,
                    &choices.machines,
                );
                if !target_named {
                    let names: Vec<String> = same_name_hosts
                        .iter()
                        .map(|h| choices.machine_name(h))
                        .collect();
                    return Err(ask_on_which_machine(&names));
                }
            }
        }
        Ok(())
    }

    /// One of several jobs Alfred proposed from one clean message, held to the
    /// same rules as a single job: you named its project (or there is only
    /// one), it uses only agents you named (when you named any), and every
    /// agent in its thread can run the mode. Returns the destination with ids.
    pub(crate) fn check_extra_delegation(&self, assistant: &PersonalAssistant, event_id: &str, project: &ProjectRef, brief: &str, destination: &TaskDestination, mode: TaskMode) -> Result<TaskDestination, String> {
        let (text, _) = Self::handoff_human_text(assistant, event_id)?;
        let choices = self.handoff_choices(assistant)?;
        let label = choices.project_label(project);
        let key = project_key(project);
        let names = choices.project_names().into_iter().filter(|n| n.id == key).collect::<Vec<_>>();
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
        if choices.skipped_thread && !choices.is_remote(project) && !asked_for() {
            let job = destination.new_thread_title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(brief);
            let job = job.trim().lines().next().unwrap_or_default().chars().take(80).collect::<String>();
            return Err(format!("I can't open one of your saved threads, so I don't know where \"{job}\" should go. Send that job again and say which thread, or \"new thread\"."));
        }
        let agent_pool = choices.agent_names_for(Some(project));
        let mut destination = destination.clone();
        if !destination.workers.is_empty() {
            let all = agent_pool.iter().map(|n| super::WorkerChoice { id: n.id.clone(), name: n.name.clone() }).collect::<Vec<_>>();
            destination.workers = super::resolve_worker_words(&all, &destination.workers).ok_or("I couldn't tell which agents one of the jobs was for.")?;
        }
        let asked = intent::named_workers(&text, &agent_pool, false);
        if let Some(extra) = destination.workers.iter().find(|id| !asked.is_empty() && !asked.contains(id)) {
            return Err(format!("one of the jobs used {}, who you didn't name.", choices.name_in(Some(project), extra)));
        }
        if mode == TaskMode::Isolated {
            if choices.is_remote(project) {
                let blocked: Vec<String> = match destination.thread_id.as_deref() {
                    Some(id) => choices
                        .remote_thread_workers_for(project, id)
                        .unwrap_or(&[])
                        .iter()
                        .filter(|w| !w.isolated_capable)
                        .map(|w| w.name.clone())
                        .collect(),
                    None => destination
                        .workers
                        .iter()
                        .filter(|id| {
                            !choices
                                .remote_agents_for(project)
                                .iter()
                                .any(|a| a.id == **id && a.isolated_capable)
                        })
                        .map(|id| choices.name_in(Some(project), id))
                        .collect(),
                };
                if !blocked.is_empty() {
                    return Err(format!("{} can't work in a separate copy of {label}.", join_names(&blocked, "and")));
                }
            } else {
                let present = match destination.thread_id.as_deref() {
                    Some(id) => self.store().room(id).ok().flatten().map(|r| r.snapshot.participants).unwrap_or_default(),
                    None => destination.workers.iter().filter_map(|id| choices.profile(id).cloned()).collect(),
                };
                let blocked = present.iter().filter(|p| !crate::assistant_isolation::isolated_capable(p)).map(|p| choices.name(p.id.as_str())).collect::<Vec<_>>();
                if !blocked.is_empty() {
                    return Err(format!("{} can't work in a separate copy of {label}.", join_names(&blocked, "and")));
                }
            }
        }
        Ok(destination)
    }

    /// The one-line plan, written here from saved names only.
    /// `starting` sentences go in the chat (bold title); the card's plan is plain text.
    fn handoff_plan(choices: &Choices, draft: &PendingHandoff, starting: bool) -> String {
        let destination = draft.destination.as_ref();
        let team = join_names(&destination.map(|d| d.workers.iter().map(|id| choices.name_in(draft.project.as_ref(), id)).collect::<Vec<_>>()).unwrap_or_default(), "+");
        let project = draft.project.as_ref().map(|p| {
            let label = choices.project_label(p);
            if choices.is_remote(p) {
                format!("{label} on {}", crate::personal_remote::machine_phrase(&choices.machine_name(&p.host_id)))
            } else {
                label
            }
        }).unwrap_or_default();
        let raw_title = match destination {
            Some(d) if d.new_thread => d.new_thread_title.clone().unwrap_or_default(),
            Some(d) => d.thread_id.as_deref().and_then(|id| {
                draft.project.as_ref().and_then(|p| choices.thread_in(p, id)).or_else(|| choices.thread(id))
            }).map(|t| t.2.clone()).unwrap_or_default(),
            None => String::new(),
        };
        let title = if draft.project.as_ref().is_some_and(|p| choices.is_remote(p)) {
            crate::personal_remote::clean_job_title(&raw_title)
        } else {
            raw_title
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
            let labels = choices.projects.iter().map(|(p, l)| {
                if choices.is_remote(p) {
                    format!("{l} on {}", choices.machine_name(&p.host_id))
                } else {
                    l.clone()
                }
            }).take(4).collect::<Vec<_>>();
            if labels.is_empty() {
                return Settled::Refuse("I didn't start anything: no project is assigned to me yet. Assign one in Tasks first.".into());
            }
            return Settled::Wait(draft, format!("Which project: {}?", join_names(&labels, "or")));
        };
        let remote = choices.is_remote(&project);
        let label = choices.project_label(&project);
        let key = project_key(&project);
        let project_names = choices.project_names().into_iter().filter(|n| n.id == key).collect::<Vec<_>>();
        let threads = choices.threads_in(Some(&project));
        // A project with no threads yet can only take a new one; agents named so far come along.
        if threads.is_empty() && !choices.may_hide_thread(Some(&project)) && draft.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none()) {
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
        let room = destination.thread_id.as_deref().and_then(|id| choices.thread_in(&project, id)).cloned();
        // An agent you named that can't come along is said out loud, and the
        // rest waits for Start instead of starting without them.
        let mut excluded = String::new();
        if let Some((_, _, title, members)) = &room {
            let outsiders = destination.workers.iter().filter(|id| !members.contains(id)).map(|id| choices.name_in(Some(&project), id)).collect::<Vec<_>>();
            destination.workers.retain(|id| members.contains(id));
            let eligible = if remote {
                members.clone()
            } else {
                members.iter().filter(|id| choices.profile(id).is_none_or(crate::assistant_service::task_worker_eligible)).cloned().collect::<Vec<_>>()
            };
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
                let names = eligible.iter().map(|id| choices.name_in(Some(&project), id)).collect::<Vec<_>>();
                let lead = if outsiders.is_empty() { String::new() } else { format!("{} isn't in {title}. ", join_names(&outsiders, "and")) };
                return Settled::Wait(draft, format!("{lead}Who in {title} should take it: {}? Or say new thread.", join_names(&names, "or")));
            }
        } else if remote {
            let r_agents = choices.remote_agents_for(&project);
            let unsaved = destination.workers.iter().filter(|id| !r_agents.iter().any(|a| a.id == **id)).map(|id| choices.name_in(Some(&project), id)).collect::<Vec<_>>();
            destination.workers.retain(|id| r_agents.iter().any(|a| a.id == *id));
            if !unsaved.is_empty() && destination.workers.is_empty() {
                draft.destination = Some(destination);
                draft.missing = HandoffSlot::Workers;
                let names = r_agents.iter().map(|a| a.name.clone()).take(4).collect::<Vec<_>>();
                if names.is_empty() {
                    return Settled::Refuse(format!("I didn't start anything: {} has no saved agents for {label}.", choices.machine_name(&project.host_id)));
                }
                return Settled::Wait(draft, format!("{} isn't one of the saved agents on {}. Who should take it: {}?", join_names(&unsaved, "and"), choices.machine_name(&project.host_id), join_names(&names, "or")));
            }
            if !unsaved.is_empty() {
                excluded = format!("{} isn't one of the saved agents on {}", join_names(&unsaved, "and"), choices.machine_name(&project.host_id));
                draft.confirm_required = true;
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
            let names = if remote {
                let r_agents = choices.remote_agents_for(&project);
                let mut able = r_agents.iter().filter(|a| draft.mode == TaskMode::ReadOnly || a.isolated_capable).map(|a| a.name.clone()).take(4).collect::<Vec<_>>();
                if able.is_empty() {
                    able = r_agents.iter().map(|a| a.name.clone()).take(4).collect();
                }
                able
            } else {
                let mut able = choices.agents.iter().filter(|p| draft.mode == TaskMode::ReadOnly || crate::assistant_isolation::isolated_capable(p))
                    .map(|p| p.display_name.clone()).take(4).collect::<Vec<_>>();
                if able.is_empty() {
                    able = choices.agents.iter().map(|p| p.display_name.clone()).take(4).collect();
                }
                able
            };
            if names.is_empty() {
                return Settled::Refuse("I didn't start anything: you have no saved agents I can put in a new thread. Add an agent first, or add the job to an existing thread.".into());
            }
            return Settled::Wait(draft, format!("Who should take it: {}?", join_names(&names, "or")));
        }

        // A separate copy needs every agent that will be in the thread to support it.
        if draft.mode == TaskMode::Isolated {
            if remote {
                let blocked: Vec<String> = match destination.thread_id.as_deref() {
                    Some(id) => choices
                        .remote_thread_workers_for(&project, id)
                        .unwrap_or(&[])
                        .iter()
                        .filter(|w| !w.isolated_capable)
                        .map(|w| w.id.clone())
                        .collect(),
                    None => destination
                        .workers
                        .iter()
                        .filter(|id| {
                            !choices
                                .remote_agents_for(&project)
                                .iter()
                                .any(|a| a.id == **id && a.isolated_capable)
                        })
                        .cloned()
                        .collect(),
                };
                if !blocked.is_empty() {
                    let blocked_names = join_names(&blocked.iter().map(|id| choices.name_in(Some(&project), id)).collect::<Vec<_>>(), "and");
                    let r_agents = choices.remote_agents_for(&project);
                    let able = destination.workers.iter().filter(|id| !blocked.contains(id) && r_agents.iter().any(|a| a.id == **id && a.isolated_capable)).cloned().collect::<Vec<_>>();
                    let suggestion = if able.is_empty() {
                        r_agents.iter().find(|a| a.isolated_capable).map(|a| vec![a.id.clone()]).unwrap_or_default()
                    } else { able };
                    if suggestion.is_empty() {
                        return Settled::Refuse(format!("I didn't start anything: {blocked_names} can't work in a separate copy of {label}, and none of your other agents can either."));
                    }
                    let names = join_names(&suggestion.iter().map(|id| choices.name_in(Some(&project), id)).collect::<Vec<_>>(), "+");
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
            } else {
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
        }

        draft.destination = Some(destination);
        if draft.confirm_required {
            draft.missing = HandoffSlot::Confirm;
            let plan = Self::handoff_plan(choices, &draft, false);
            draft.plan = Some(plan.clone());
            let lead = if excluded.is_empty() { String::new() } else { format!("{excluded}. ") };
            return Settled::Wait(draft, format!("{lead}{plan}. Tap Start or say go."));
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
        // "Stop Helius" or "not in Helius" names a project without choosing it.
        let names = choices.project_names();
        if (draft.missing == HandoffSlot::Project && intent::turns_down(text, &names))
            || (crate::assistant_handoff_reply::named_stop(text).is_some() && !intent::project_picks(text, &names).is_empty())
        {
            return Ok(None);
        }
        if intent::leaves_out_a_machine(text, &choices.machines) {
            return Ok(None);
        }
        let mut next = draft.clone();
        let mut changed = false;
        let mut follow_machine = intent::machine_pick(text, &choices.machines);
        let mut wants_local = !choices.machines.is_empty()
            && intent::picks_local_machine(text, draft.missing == HandoffSlot::Project);
        // The project named in the answer decides here too, as in the first message. A loose
        // word about the work ("the Windows build") picks a computer only when it is all
        // there is to the answer.
        let mut named = intent::project_picks(text, &choices.project_names());
        if named.is_empty() && draft.missing == HandoffSlot::Project && intent::only_chooses(text, &names, &choices.machines) {
            named = intent::projects_mentioned(text, &choices.project_names());
        }
        let named: Vec<ProjectRef> = named
            .iter()
            .filter_map(|key| choices.project_by_key(key))
            .collect();
        if !wants_local && intent::machine_cue_is_loose(text, &choices.machines) {
            let keep = match &follow_machine {
                MachineChoice::One(host) => {
                    named.iter().any(|p| &p.host_id == host) || (named.is_empty() && text.split_whitespace().count() <= 3)
                }
                _ => named.len() != 1,
            };
            if !keep {
                follow_machine = MachineChoice::None;
            }
        }
        // A computer named without a project counts only when the answer does nothing but
        // choose it: "Studio Mac is asleep" or "why Studio Mac?" starts nothing there.
        if named.is_empty() && (wants_local || !matches!(follow_machine, MachineChoice::None)) {
            if draft.missing == HandoffSlot::Project {
                let mut known = names.clone();
                known.extend(choices.projects.iter().flat_map(|(p, _)| choices.agent_names_for(Some(p))));
                known.extend(choices.threads_on_host(None));
                if !intent::only_chooses(text, &known, &choices.machines) {
                    return Ok(None);
                }
            } else if intent::asks_or_denies(text) {
                follow_machine = MachineChoice::None;
                wants_local = false;
            }
        }
        let said = match (&follow_machine, wants_local) {
            (MachineChoice::One(host), false) => Some(host.as_str()),
            (MachineChoice::None, true) => Some(choices.host_id.as_str()),
            _ => None,
        };
        if let (Some(host), Some(project)) = (said.filter(|host| !named.iter().any(|p| p.host_id == *host)), named.first()) {
            return Ok(Some(format!(
                "I didn't start anything: {} is on {}, not {}. Tell me which project and computer you want.",
                choices.project_label(project),
                choices.machine_name(&project.host_id),
                choices.machine_name(host),
            )));
        }
        let follow_host = match (&follow_machine, wants_local) {
            (MachineChoice::One(host_id), false) => Some(host_id.as_str()),
            (MachineChoice::None, true) => Some(choices.host_id.as_str()),
            (MachineChoice::Ambiguous(names), false) if draft.missing == HandoffSlot::Project => {
                return Ok(Some(ask_on_which_machine(names)));
            }
            (MachineChoice::Ambiguous(names), true) if draft.missing == HandoffSlot::Project => {
                let mut all = vec![choices.machine_name(&choices.host_id)];
                all.extend(names.iter().cloned());
                return Ok(Some(ask_on_which_machine(&all)));
            }
            (MachineChoice::One(host_id), true) if draft.missing == HandoffSlot::Project => {
                let names = vec![
                    choices.machine_name(&choices.host_id),
                    choices.machine_name(host_id),
                ];
                return Ok(Some(ask_on_which_machine(&names)));
            }
            _ => None,
        };
        let follow_project = intent::project_pick(text, &choices.project_names_for(follow_host))
            .or_else(|| (draft.missing == HandoffSlot::Project).then(|| intent::bare_choice(text, &choices.project_names_for(follow_host))).flatten())
            .and_then(|key| choices.project_by_key(&key))
            .or_else(|| (named.len() == 1).then(|| named[0].clone()))
            .or_else(|| {
                // Answering "On the PC or the MacBook?" / "On this machine or the MacBook?"
                // with "MacBook", "the PC", or "this machine": combine the chosen machine
                // with the original request's project name.
                let host_id = follow_host.filter(|_| named.is_empty())?;
                let orig_picks = intent::project_picks(&draft.original_request, &choices.project_names_for(Some(host_id)));
                if orig_picks.len() == 1 {
                    return choices.project_by_key(&orig_picks[0]);
                }
                let on_host: Vec<_> = choices.projects.iter().filter(|(p, _)| p.host_id == host_id).collect();
                (on_host.len() == 1).then(|| on_host[0].0.clone())
            });
        if let Some(project) = follow_project.filter(|p| next.project.as_ref() != Some(p)) {
            let was_unset = draft.project.is_none();
            next.project = Some(project.clone());
            // A thread from another project no longer applies; the agents you named still do.
            next.destination = next.destination.map(|d| if d.new_thread { TaskDestination { thread_id: None, ..d } }
                else { TaskDestination { thread_id: None, workers: d.workers, new_thread: false, new_thread_title: None } });
            if was_unset {
                // Re-resolve thread and worker ids from the original request against this
                // newly chosen machine's project so host-scoped ids always match.
                let key = project_key(&project);
                let proj_names = choices
                    .project_names()
                    .into_iter()
                    .filter(|n| n.id == key)
                    .collect::<Vec<_>>();
                let orig_workers = intent::named_workers(
                    &next.original_request,
                    &choices.agent_names_for(Some(&project)),
                    false,
                );
                if next.destination.as_ref().is_none_or(|d| !d.new_thread && d.thread_id.is_none()) {
                    match intent::thread_pick(&next.original_request, &choices.threads_in(Some(&project))) {
                        Some(ThreadPick::Existing(id)) => {
                            let workers = if orig_workers.is_empty() {
                                next.destination.as_ref().map(|d| d.workers.clone()).unwrap_or_default()
                            } else {
                                orig_workers.clone()
                            };
                            next.destination = Some(TaskDestination {
                                thread_id: Some(id),
                                workers,
                                new_thread: false,
                                new_thread_title: None,
                            });
                        }
                        Some(ThreadPick::New { title }) => {
                            let workers = if orig_workers.is_empty() {
                                next.destination.as_ref().map(|d| d.workers.clone()).unwrap_or_default()
                            } else {
                                orig_workers.clone()
                            };
                            let resolved_title = title
                                .and_then(|t| intent::trim_project_tail(&t, &proj_names))
                                .or_else(|| intent::new_title_in(&next.original_request, &proj_names))
                                .or_else(|| intent::topic_title(&next.original_request));
                            next.destination = Some(TaskDestination {
                                thread_id: None,
                                workers,
                                new_thread: true,
                                new_thread_title: resolved_title,
                            });
                        }
                        None => {}
                    }
                }
                if !orig_workers.is_empty() {
                    let destination = next.destination.get_or_insert(TaskDestination {
                        thread_id: None,
                        workers: vec![],
                        new_thread: false,
                        new_thread_title: None,
                    });
                    destination.workers = orig_workers;
                }
            }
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
        let named = intent::named_workers(text, &choices.agent_names_for(next.project.as_ref()), bare);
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
            return Ok(format!("{} is also waiting for you. Tap Start to begin the new job, or answer {} in its question.", question.worker_name, question.worker_name));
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

    /// A tap on Start or Cancel from the app. Returns the typed outcome
    /// (local task or remote job), or None when cancelled.
    pub(crate) fn personal_handoff_tap(self: &std::sync::Arc<Self>, assistant_id: &str, draft_id: &str, expected_revision: u64, start: bool) -> Result<Option<HandoffOutcome>, String> {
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
