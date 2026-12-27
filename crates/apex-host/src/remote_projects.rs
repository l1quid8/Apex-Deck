use crate::personal::{
    now, EventSource, EventState, OutsideSource, PersonalAssistant, MAX_SETTLED_TASKS,
};
use crate::Host;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Book {
    grants: Vec<Binding>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    revoked: std::collections::BTreeSet<String>,
    jobs: Vec<Job>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Binding {
    endpoint: String,
    grant: Grant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    posted: Option<Posted>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Posted {
    job_id: String,
    revision: u64,
    message_id: String,
}

impl Binding {
    fn posted_message<'a>(
        &self,
        a: &'a PersonalAssistant,
        job: &Job,
    ) -> Option<&'a crate::personal::PersonalMessage> {
        let posted = self.posted.as_ref()?;
        if posted.job_id != job.id || posted.revision != job.revision {
            return None;
        }
        a.messages.iter().rev().find(|m| {
            m.id == posted.message_id
                && m.role == "assistant"
                && m.kind == "chat"
                && m.at > a.conversation_from
                && m.legacy.is_none()
                && m.card.is_none()
        })
    }
}

fn remember_post(a: &mut PersonalAssistant, grant: &Grant) {
    let Some(job) = a.remote_projects.active(&grant.id) else {
        return;
    };
    let Some(message) = a.messages.last() else {
        return;
    };
    let posted = Posted {
        job_id: job.id.clone(),
        revision: job.revision,
        message_id: message.id.clone(),
    };
    if let Some(link) = a
        .remote_projects
        .grants
        .iter_mut()
        .find(|b| b.grant.id == grant.id)
    {
        link.posted = Some(posted);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    id: String,
    computer_id: String,
    computer: String,
    project: String,
    worker: String,
    isolated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RemoteProjectMode")]
pub enum Mode {
    ReadOnly,
    Isolated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RemoteProjectState")]
pub enum State {
    Waiting,
    Proposed,
    Queued,
    Running,
    Question,
    Review,
    Paused,
    Uncertain,
    Failed,
    Cancelled,
    Done,
}

impl State {
    fn terminal(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled | Self::Done)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "RemoteProjectSnapshot")]
pub struct Snapshot {
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "RemoteProjectControl")]
pub enum Control {
    Cancel,
    Answer { text: String },
    FollowUp { text: String },
    RequestChanges { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Pending {
    id: String,
    control: Control,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Quote {
    message_id: String,
    role: String,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Job {
    id: String,
    grant_id: String,
    event_id: String,
    message_id: String,
    mode: Mode,
    request: String,
    context: Vec<Quote>,
    revision: u64,
    snapshot: Snapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_control: Option<Pending>,
    updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    grants: Vec<Grant>,
    jobs: Vec<JobView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobView {
    id: String,
    grant_id: String,
    message_id: String,
    mode: Mode,
    revision: u64,
    snapshot: Snapshot,
    pending: bool,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "RemoteProjectAction")]
pub enum Action {
    Chat {
        request_id: String,
        text: String,
        expected_after_event: u64,
        expected_after_message: u64,
        action: ChatAction,
    },
    Disconnect {
        expected_revision: u64,
    },
    Queue {
        event_id: String,
        message_id: String,
        mode: Mode,
        #[serde(default)]
        context: Vec<String>,
    },
    Control {
        job_id: String,
        revision: u64,
        snapshot: Snapshot,
        control: Control,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "RemoteProjectChatAction")]
pub enum ChatAction {
    Queue {
        mode: Mode,
    },
    Control {
        job_id: String,
        revision: u64,
        snapshot: Snapshot,
        control: Control,
    },
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "RemoteProjectBridge")]
pub enum Bridge {
    Register {
        computer_id: String,
        computer: String,
        project: String,
        worker: String,
        isolated: bool,
    },
    Poll,
    Revoke,
    Report {
        job_id: String,
        revision: u64,
        snapshot: Snapshot,
        #[serde(default)]
        resolved_control: Option<String>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Receipt {
    Accepted,
    Paused,
    Revoked,
    Idle,
    Work { job: Box<Job> },
}

impl Book {
    pub fn is_empty(&self) -> bool {
        self.grants.is_empty() && self.jobs.is_empty() && self.revoked.is_empty()
    }

    pub(crate) fn view(&self, owner: &PersonalAssistant) -> Option<View> {
        (!self.grants.is_empty() || !self.jobs.is_empty()).then(|| View {
            grants: self.grants.iter().map(|g| g.grant.clone()).collect(),
            jobs: self
                .jobs
                .iter()
                .filter(|job| {
                    !job.snapshot.state.terminal()
                        || owner
                            .messages
                            .iter()
                            .any(|m| m.id == job.message_id && m.at >= owner.conversation_from)
                })
                .map(|job| JobView {
                    id: job.id.clone(),
                    grant_id: job.grant_id.clone(),
                    message_id: job.message_id.clone(),
                    mode: job.mode,
                    revision: job.revision,
                    snapshot: job.snapshot.clone(),
                    pending: job.pending.is_some(),
                    updated_at: job.updated_at,
                })
                .collect(),
        })
    }

    pub fn has_active(&self) -> bool {
        self.jobs.iter().any(|j| !j.snapshot.state.terminal())
    }

    pub(crate) fn active_statuses<'a>(
        &'a self,
        owner: &'a str,
    ) -> impl Iterator<Item = (State, bool)> + 'a {
        self.summary_statuses(owner, None)
    }

    pub(crate) fn summary_statuses<'a>(
        &'a self,
        owner: &'a str,
        brief: Option<(&'a PersonalAssistant, u64)>,
    ) -> impl Iterator<Item = (State, bool)> + 'a {
        self.active_links(owner)
            .filter(move |(link, job)| {
                !brief.is_some_and(|(a, since)| {
                    link.posted_message(a, job).is_some_and(|m| m.at >= since)
                })
            })
            .map(|(_, job)| (job.snapshot.state, job.pending.is_some()))
    }

    fn active_links<'a>(
        &'a self,
        owner: &'a str,
    ) -> impl Iterator<Item = (&'a Binding, &'a Job)> + 'a {
        self.grants
            .iter()
            .filter(move |link| {
                link.grant.computer_id != owner && !self.revoked.contains(&link.grant.id)
            })
            .filter_map(|link| self.active(&link.grant.id).map(|job| (link, job)))
    }

    fn active(&self, grant: &str) -> Option<&Job> {
        self.jobs
            .iter()
            .find(|j| j.grant_id == grant && !j.snapshot.state.terminal())
    }

    fn disconnect(&mut self, grant_id: &str) {
        self.revoked.insert(grant_id.to_owned());
        self.grants.retain(|g| g.grant.id != grant_id);
        for job in self
            .jobs
            .iter_mut()
            .filter(|j| j.grant_id == grant_id && !j.snapshot.state.terminal())
        {
            job.revision += 1;
            job.updated_at = now();
            job.pending = None;
            job.snapshot.state = State::Failed;
            job.snapshot.question_id = None;
            job.snapshot.summary = Some(
                "Link removed. Check the original project for any work already started.".into(),
            );
        }
    }

    fn publish(&mut self, endpoint: &str, grant: Grant) -> Result<(), String> {
        if !id(&grant.computer_id)
            || !matches!(grant.computer.as_str(), "Mac" | "PC")
            || !label(&grant.project)
            || !label(&grant.worker)
        {
            return Err("Choose a saved project and worker on this computer.".into());
        }
        if let Some(binding) = self.grants.iter().find(|b| b.grant.id == grant.id) {
            return if binding.endpoint == endpoint && binding.grant == grant {
                Ok(())
            } else {
                Err(
                    "This project grant has changed. Remove it on the original computer first."
                        .into(),
                )
            };
        }
        if self.jobs.iter().any(|j| j.grant_id == grant.id)
            || self
                .grants
                .iter()
                .any(|b| (b.grant.computer_id == grant.computer_id) != (b.endpoint == endpoint))
        {
            return Err("Choose a new project grant on the original paired computer.".into());
        }
        self.grants.push(Binding {
            endpoint: endpoint.into(),
            grant,
            posted: None,
        });
        Ok(())
    }
}

fn id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.'))
}

fn label(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 200
        && !value
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

fn available(a: &PersonalAssistant) -> bool {
    !a.paused && a.archived_at.is_none() && !a.privacy.local_only
}

fn queue(
    a: &mut PersonalAssistant,
    grant: &Grant,
    event_id: String,
    message_id: String,
    mode: Mode,
    context: Vec<String>,
) -> Result<(), String> {
    if let Some(existing) = a
        .remote_projects
        .jobs
        .iter()
        .find(|j| j.grant_id == grant.id && j.event_id == event_id)
    {
        return if existing.message_id == message_id
            && existing.mode == mode
            && existing.context.iter().map(|q| &q.message_id).eq(&context)
        {
            Ok(())
        } else {
            Err("The project request already has a different scope.".into())
        };
    }
    let event = a
        .events
        .iter()
        .find(|e| e.id == event_id && e.state == EventState::Done)
        .ok_or("Choose a finished conversation turn.")?;
    let EventSource::Human { text, .. } = &event.source else {
        return Err("Only a message you sent can request project work.".into());
    };
    let visible = |m: &&crate::personal::PersonalMessage| {
        m.at >= a.conversation_from && m.kind == "chat" && m.legacy.is_none()
    };
    let original = a
        .messages
        .iter()
        .filter(visible)
        .find(|m| {
            m.role == "human"
                && m.id == message_id
                && m.event_id.as_deref() == Some(&event_id)
                && m.text == *text
        })
        .ok_or("The original message is no longer available.")?;
    let mut bytes = text.len();
    let mut quotes = vec![];
    for message in context {
        let m = a
            .messages
            .iter()
            .filter(visible)
            .find(|m| {
                m.id == message
                    && m.id != original.id
                    && matches!(m.role.as_str(), "human" | "assistant")
            })
            .ok_or("A selected message is unavailable. Review the project context.")?;
        bytes += m.text.len();
        if bytes > 16_000 || quotes.iter().any(|q: &Quote| q.message_id == m.id) {
            return Err("Choose fewer messages to fit the project brief.".into());
        }
        quotes.push(Quote {
            message_id: m.id.clone(),
            role: m.role.clone(),
            text: m.text.clone(),
        });
    }
    let request = text.clone();
    enqueue(
        a,
        grant,
        event_id.clone(),
        message_id,
        mode,
        request,
        quotes,
    )?;
    a.post(
        "system",
        "update",
        format!(
            "Waiting for {} to prepare a proposal for {}. Review it there before work starts.",
            grant.computer, grant.project
        ),
        None,
        Some(event_id),
        now(),
    );
    Ok(())
}

fn enqueue(
    a: &mut PersonalAssistant,
    grant: &Grant,
    event_id: String,
    message_id: String,
    mode: Mode,
    request: String,
    context: Vec<Quote>,
) -> Result<(), String> {
    if mode == Mode::Isolated && !grant.isolated {
        return Err("This computer allows read-only work for this project.".into());
    }
    if request.len() > 16_000 || request.trim().is_empty() {
        return Err("The request must fit in a single Deck project brief.".into());
    }
    let book = &mut a.remote_projects;
    if book.active(&grant.id).is_some() {
        return Err("Finish or cancel the current request for this project first.".into());
    }
    if book.jobs.len() >= MAX_SETTLED_TASKS {
        let removable = book.jobs.iter().position(|j| {
            j.snapshot.state.terminal() && !a.messages.iter().any(|m| m.id == j.message_id)
        });
        if let Some(pos) = removable {
            book.jobs.remove(pos);
        } else {
            return Err(
                "The project history is full. Finish open work before requesting more.".into(),
            );
        }
    }
    book.jobs.push(Job {
        id: format!("job:{}:{event_id}", grant.id),
        grant_id: grant.id.clone(),
        event_id,
        message_id,
        mode,
        request,
        context,
        revision: 1,
        snapshot: Snapshot {
            state: State::Waiting,
            task_id: None,
            thread_id: None,
            run_id: None,
            task_revision: None,
            question_id: None,
            summary: None,
        },
        pending: None,
        last_control: None,
        updated_at: now(),
    });
    Ok(())
}

fn control(
    a: &mut PersonalAssistant,
    grant_id: &str,
    job_id: &str,
    revision: u64,
    snapshot: Snapshot,
    control: Control,
) -> Result<(), String> {
    let job = a
        .remote_projects
        .jobs
        .iter_mut()
        .find(|j| j.id == job_id && j.grant_id == grant_id)
        .ok_or("Project request not found.")?;
    let receipt = Pending {
        id: format!("{job_id}:{revision}"),
        control,
    };
    if job.pending.as_ref() == Some(&receipt) || job.last_control.as_ref() == Some(&receipt) {
        return Ok(());
    }
    if job.revision != revision
        || job.snapshot != snapshot
        || (job.pending.is_some() && receipt.control != Control::Cancel)
        || snapshot.state.terminal()
    {
        return Err("This project task changed. Review its latest status first.".into());
    }
    match &receipt.control {
        Control::Cancel
            if job
                .pending
                .as_ref()
                .is_some_and(|p| p.control == Control::Cancel) =>
        {
            return Ok(())
        }
        Control::Cancel => (),
        Control::Answer { text } if snapshot.state == State::Question && valid_note(text) => (),
        Control::RequestChanges { text } if snapshot.state == State::Review && valid_note(text) => {
            ()
        }
        Control::FollowUp { text }
            if snapshot.state == State::Running
                && snapshot.thread_id.is_some()
                && snapshot.run_id.is_some()
                && valid_note(text) =>
        {
            ()
        }
        _ => return Err("This response no longer matches the project task.".into()),
    }
    job.pending = Some(receipt);
    job.updated_at = now();
    job.revision += 1;
    Ok(())
}

fn valid_note(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4000
}

fn has_attachment(text: &str) -> bool {
    text.lines().any(|line| {
        matches!(
            line.trim().split_once(':').map(|s| s.0),
            Some(
                "Attached file"
                    | "Attached image"
                    | "Attached video"
                    | "Attached audio"
                    | "Attached folder"
            )
        )
    })
}

fn address(book: &Book, grant: &Grant) -> Option<String> {
    let name = grant.project.trim();
    let folded = name.to_lowercase();
    let reserved = folded.starts_with("link ")
        || ["work ", "request "].iter().any(|prefix| {
            folded
                .strip_prefix(prefix)
                .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
        });
    if !reserved
        && !book
            .grants
            .iter()
            .any(|b| b.grant.id != grant.id && b.grant.project.trim().to_lowercase() == folded)
    {
        return Some(name.into());
    }
    let short = grant.id.get(..8)?.to_ascii_uppercase();
    (!book.grants.iter().any(|b| {
        b.grant.id != grant.id
            && b.grant
                .id
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case(&short))
    }))
    .then(|| format!("link {short}"))
}

fn review_hint(grant: &Grant, target: Option<&str>, purpose: &str) -> String {
    match target {
        Some(name) => format!("On your {}, say “review {name}” {purpose}.", grant.computer),
        None => format!(
            "Check the matching project link in Settings on your {}.",
            grant.computer
        ),
    }
}

fn short_choices(summary: &str) -> bool {
    let Some((question, choices)) = summary.split_once('\n') else {
        return false;
    };
    question.ends_with('?')
        && choices.contains('\n')
        && choices.split('\n').all(|choice| {
            !choice.trim().is_empty()
                && choice.len() <= 50
                && choice.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
        })
}

fn question_intro(
    grant: &Grant,
    target: Option<&str>,
    summary: Option<&str>,
    direct: bool,
) -> String {
    match (target, summary) {
        (Some(_), Some(words)) if direct && short_choices(words) => {
            format!("{} has a question.", grant.worker)
        }
        (Some(name), Some(_)) => format!(
            "To answer {}, say “Tell {name}” followed by your reply.",
            grant.worker
        ),
        _ => format!(
            "Check the question about {} on your {}.",
            grant.project, grant.computer
        ),
    }
}

pub(crate) fn question_review(a: &PersonalAssistant) -> Option<String> {
    if !available(a) {
        return None;
    }
    let mut waiting = a
        .remote_projects
        .active_links(&a.host_id)
        .filter(|(_, j)| j.snapshot.state == State::Question && j.pending.is_none());
    let (link, job) = waiting.next()?;
    let grant = &link.grant;
    if waiting.next().is_some()
        || !a.messages.iter().any(|m| {
            m.id == job.message_id
                && m.event_id.as_ref() == Some(&job.event_id)
                && m.at > a.conversation_from
                && m.role == "human"
                && m.kind == "chat"
                && m.legacy.is_none()
        })
    {
        return None;
    }
    let summary = job.snapshot.summary.as_deref().filter(|s| valid_note(s))?;
    let target = address(&a.remote_projects, grant)?;
    let intro = question_intro(grant, Some(&target), Some(summary), false);
    Some(format!("{intro}\n{summary}"))
}

fn chat(
    a: &mut PersonalAssistant,
    grant: &Grant,
    request: &str,
    text: &str,
    after_event: u64,
    after_message: u64,
    action: ChatAction,
) -> Result<(), String> {
    use crate::personal::controls::{check_chat_turn, record_chat_turn};
    use sha2::{Digest, Sha256};

    let payload = serde_json::to_vec(&(&grant.id, text, after_event, after_message, &action))
        .map_err(|_| "Check the project request.")?;
    let marker = format!("project-chat:{:x}", Sha256::digest(payload));
    if check_chat_turn(a, request, &marker, text, after_event, after_message)?.is_some() {
        return Ok(());
    }
    let text = text.trim();
    if has_attachment(text) {
        return Err("Send the project request as text without attachments.".into());
    }
    let computer = &grant.computer;
    match action {
        ChatAction::Queue { mode } => {
            let reply = if mode == Mode::Isolated {
                format!("I’ve queued a request for an isolated copy on your {computer}.")
            } else {
                format!("I’ve queued a read-only request for your {computer}.")
            };
            let event = record_chat_turn(a, request, marker, text, reply, now());
            let message = a
                .messages
                .iter()
                .rev()
                .find(|m| m.role == "human" && m.event_id.as_ref() == Some(&event))
                .ok_or("The original request is no longer available.")?;
            enqueue(
                a,
                grant,
                event,
                message.id.clone(),
                mode,
                text.to_owned(),
                vec![],
            )?;
            remember_post(a, grant);
            Ok(())
        }
        ChatAction::Control {
            job_id,
            revision,
            snapshot,
            control: intent,
        } => {
            let job = a
                .remote_projects
                .active(&grant.id)
                .filter(|job| {
                    job.id == job_id && job.revision == revision && job.snapshot == snapshot
                })
                .ok_or("The project changed. Check the latest message before replying.")?;
            if let Control::Answer { text: note }
            | Control::RequestChanges { text: note }
            | Control::FollowUp { text: note } = &intent
            {
                if has_attachment(note)
                    || !(text.ends_with(note)
                        || text.trim_end_matches(['.', '!']).trim_end().ends_with(note))
                {
                    return Err("Send only the words you typed in this reply.".into());
                }
            }
            let target = address(&a.remote_projects, grant);
            let hint = |why| review_hint(grant, target.as_deref(), why);
            let reply = match &intent {
                Control::Cancel
                    if job
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.control == Control::Cancel) =>
                {
                    return Err("Cancellation is already waiting for your computer.".into())
                }
                Control::Cancel if snapshot.state == State::Waiting => {
                    "I’ve requested cancellation before work starts.".into()
                }
                Control::Cancel => {
                    format!("I’ve requested cancellation. {}", hint("to confirm it"))
                }
                Control::FollowUp { .. } => format!(
                    "{} Then say it again to review and send your follow-up.",
                    hint("to confirm stopping the current turn")
                ),
                Control::Answer { .. } => format!(
                    "I’ve saved your answer. {}",
                    hint("to check it before sending")
                ),
                Control::RequestChanges { .. } => format!(
                    "I’ve saved your feedback. {}",
                    hint("to confirm the changes you want")
                ),
            };
            control(a, &grant.id, &job_id, revision, snapshot, intent)?;
            record_chat_turn(a, request, marker, text, reply, now());
            if let Some(row) = a.messages.last_mut() {
                row.outside = Some(OutsideSource::Report);
            }
            remember_post(a, grant);
            Ok(())
        }
    }
}

fn report(
    a: &mut PersonalAssistant,
    grant: &Grant,
    job_id: &str,
    revision: u64,
    next: Snapshot,
    resolved: Option<String>,
) -> Result<(), String> {
    let target = address(&a.remote_projects, grant);
    let direct = a.remote_projects.active_links(&a.host_id).count() == 1;
    let already_shown = next.state == State::Done
        && next.summary.as_deref().is_some_and(|summary| {
            a.remote_projects.active_links(&a.host_id).any(|(link, j)| {
                j.id == job_id
                    && j.snapshot.state == State::Review
                    && j.pending.is_none()
                    && j.snapshot.run_id == next.run_id
                    && j.snapshot.summary == next.summary
                    && link.posted_message(a, j).is_some_and(|m| {
                        m.outside == Some(OutsideSource::Report)
                            && m.event_id.as_ref() == Some(&j.event_id)
                            && m.text
                                .strip_suffix(summary)
                                .is_some_and(|prefix| prefix.ends_with('\n'))
                    })
            })
        });
    let job = a
        .remote_projects
        .jobs
        .iter_mut()
        .find(|j| j.id == job_id && j.grant_id == grant.id)
        .ok_or("Project job no longer exists.")?;
    if job.snapshot == next
        && resolved
            .as_deref()
            .is_none_or(|s| job.last_control.as_ref().is_some_and(|r| r.id == s))
    {
        return Ok(());
    }
    let previous = &job.snapshot;
    if revision != job.revision || previous.state.terminal() || next.state == State::Waiting {
        return Err("The project status changed. Check this request again.".into());
    }
    if let Some(ref cid) = resolved {
        if job.pending.as_ref().is_none_or(|p| p.id != *cid) {
            return Err("That project reply is stale.".into());
        }
    }
    if next.summary.as_ref().is_some_and(|text| !valid_note(text))
        || [
            &next.task_id,
            &next.thread_id,
            &next.run_id,
            &next.question_id,
        ]
        .into_iter()
        .flatten()
        .any(|s| !id(s))
        || (next.state == State::Question) != next.question_id.is_some()
        || next.task_id.is_some() != next.task_revision.is_some()
        || (next.task_id.is_none()
            && (!matches!(
                next.state,
                State::Failed | State::Uncertain | State::Cancelled
            ) || next.thread_id.is_some()
                || next.run_id.is_some()))
        || (matches!(next.state, State::Question | State::Review | State::Done)
            && (next.thread_id.is_none() || next.run_id.is_none()))
        || next.task_revision < previous.task_revision
        || (previous.task_id.is_some() && next.task_id != previous.task_id)
        || (previous.thread_id.is_some() && next.thread_id != previous.thread_id)
        || (previous.run_id != next.run_id
            && previous.run_id.is_some()
            && (next.run_id.is_none() || next.task_revision == previous.task_revision))
    {
        return Err("The project, thread or attempt does not match this request.".into());
    }
    if resolved.is_some() || next.state.terminal() {
        job.last_control = job.pending.take();
    } else if job.pending.is_some() && job.snapshot != next {
        return Err("Reconcile the pending request before updating its task.".into());
    }
    let at = now();
    job.revision += 1;
    job.updated_at = at;
    let unresolved = resolved.is_some()
        && !next.state.terminal()
        && job.snapshot.state == next.state
        && job.snapshot.question_id == next.question_id
        && job.snapshot.run_id == next.run_id;
    let state_changed = job.snapshot.state != next.state
        || job.snapshot.question_id != next.question_id
        || (matches!(next.state, State::Question | State::Review)
            && job.snapshot.summary != next.summary);
    job.snapshot = next;
    let event = Some(job.event_id.clone());
    if state_changed || unresolved {
        let Grant {
            project,
            worker,
            computer,
            ..
        } = grant;
        let mut message = match job.snapshot.state {
            _ if unresolved => format!("I couldn’t verify a change in {project}. Check your {computer} before responding again."),
            State::Done => format!("{project} is complete."),
            State::Cancelled => format!("The work on {project} was cancelled."),
            State::Failed => format!("{worker} couldn’t finish the work on {project}. Check your {computer} for details."),
            State::Review => {
                let mut body = format!("{project} is ready for review on your {computer}.");
                if let Some(name) = &target {
                    if job.mode == Mode::Isolated {
                        body.push_str(&format!(" On iPhone, say “Show changes for {name}” to inspect the changes."));
                    } else if job.snapshot.summary.is_some() {
                        body = format!("{project} is ready. On your {computer}, say “Mark {name} reviewed” to finish.");
                    }
                    body.push_str(&format!(" Say “Request changes to {name}” with feedback."));
                }
                body
            }
            State::Question => question_intro(grant, target.as_deref(), job.snapshot.summary.as_deref(), direct),
            State::Proposed if target.is_none() => {
                format!("The proposal for {project} is ready. Check the project link in Settings on your {computer}.")
            }
            State::Proposed => review_hint(grant, target.as_deref(), "to check the proposal before starting"),
            State::Running => match job.snapshot.summary.as_deref() {
                Some(summary) => format!("An update from {worker} on {project}.\n{summary}"),
                None => format!("{worker} is working on {project}."),
            },
            State::Paused | State::Uncertain => format!("Check {project} on your {computer} before continuing."),
            _ => return Ok(()),
        };
        if !unresolved
            && !already_shown
            && matches!(
                job.snapshot.state,
                State::Question | State::Review | State::Done
            )
        {
            if let Some(summary) = &job.snapshot.summary {
                message.push('\n');
                message.push_str(summary);
            }
        }
        a.post_outside(OutsideSource::Report, message, event, at);
        remember_post(a, grant);
    }
    Ok(())
}

impl Host {
    fn edit_remote_project<R>(
        &self,
        assistant_id: &str,
        expected: &str,
        grant_id: &str,
        edit: impl FnOnce(&mut PersonalAssistant) -> Result<R, String>,
    ) -> Result<R, String> {
        if self.local_host_id()? != expected
            || !(16..=64).contains(&grant_id.len())
            || !grant_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err("Verify the original project link.".into());
        }
        self.change_assistant(assistant_id, |a| {
            if a.host_id != expected {
                return Err("This assistant belongs to another machine.".into());
            }
            edit(a)
        })
    }

    pub(crate) fn remote_project_bridge(
        &self,
        assistant_id: &str,
        expected: &str,
        peer: &str,
        grant_id: &str,
        request: Bridge,
    ) -> Result<Receipt, String> {
        if peer.is_empty() {
            return Err("Pair the project computer first.".into());
        }
        self.edit_remote_project(assistant_id, expected, grant_id, |a| {
            if a.remote_projects.revoked.contains(grant_id) {
                return Ok(Receipt::Revoked);
            }
            if let Bridge::Register {
                computer_id,
                computer,
                project,
                worker,
                isolated,
            } = request
            {
                if !available(a) || computer_id == a.host_id || computer_id == "local" {
                    return Err(
                        "Choose a different computer and a running assistant with sharing enabled."
                            .into(),
                    );
                }
                a.remote_projects.publish(
                    peer,
                    Grant {
                        id: grant_id.into(),
                        computer_id,
                        computer,
                        project,
                        worker,
                        isolated,
                    },
                )?;
                return Ok(Receipt::Accepted);
            }
            let Some(binding) = a
                .remote_projects
                .grants
                .iter()
                .find(|g| g.grant.id == grant_id)
            else {
                return Ok(Receipt::Revoked);
            };
            if binding.endpoint != peer {
                return Err("Use the original paired computer for this project.".into());
            }
            let grant = binding.grant.clone();
            if matches!(request, Bridge::Revoke) {
                a.remote_projects.disconnect(grant_id);
                return Ok(Receipt::Revoked);
            }
            if !available(a) {
                return Ok(Receipt::Paused);
            }
            if let Bridge::Report {
                job_id,
                revision,
                snapshot,
                resolved_control,
            } = request
            {
                report(a, &grant, &job_id, revision, snapshot, resolved_control)?;
                return Ok(Receipt::Accepted);
            }
            Ok(match a.remote_projects.active(grant_id) {
                Some(job) => Receipt::Work {
                    job: Box::new(job.clone()),
                },
                None => Receipt::Idle,
            })
        })
    }

    pub(crate) fn remote_project_request(
        &self,
        assistant_id: &str,
        expected: &str,
        grant_id: &str,
        request: Action,
    ) -> Result<Receipt, String> {
        self.edit_remote_project(assistant_id, expected, grant_id, |a| {
            if let Action::Disconnect { expected_revision } = request {
                if a.remote_projects.revoked.contains(grant_id) {
                    return Ok(Receipt::Accepted);
                }
                if a.revision != expected_revision
                    || !a
                        .remote_projects
                        .grants
                        .iter()
                        .any(|g| g.grant.id == grant_id)
                {
                    return Err(
                        "The project link changed. Review the current job and confirm again."
                            .into(),
                    );
                }
                a.remote_projects.disconnect(grant_id);
                return Ok(Receipt::Accepted);
            }
            if !available(a) {
                return Err("Resume this assistant and check its sharing settings.".into());
            }
            let grant = a
                .remote_projects
                .grants
                .iter()
                .find(|b| b.grant.id == grant_id)
                .ok_or("The original project is no longer shared.")?
                .grant
                .clone();
            match request {
                Action::Disconnect { .. } => unreachable!(),
                Action::Chat {
                    request_id,
                    text,
                    expected_after_event,
                    expected_after_message,
                    action,
                } => chat(
                    a,
                    &grant,
                    &request_id,
                    &text,
                    expected_after_event,
                    expected_after_message,
                    action,
                )?,
                Action::Queue {
                    event_id,
                    message_id,
                    mode,
                    context,
                } => queue(a, &grant, event_id, message_id, mode, context)?,
                Action::Control {
                    job_id,
                    revision,
                    snapshot,
                    control: action,
                } => control(a, grant_id, &job_id, revision, snapshot, action)?,
            }
            Ok(Receipt::Accepted)
        })
    }
}
