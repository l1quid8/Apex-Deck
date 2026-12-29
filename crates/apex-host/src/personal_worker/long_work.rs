use super::*;

pub(crate) fn track(a: &mut PersonalAssistant, source: &str, first_child: usize, at: u64) {
    let children = &a.tasks[first_child..];
    let remote = children.iter().any(|child| {
        child.operation.as_ref().is_some_and(|op| machine::service::known(&op.tool))
    });
    if children.is_empty() || (children.len() < 2 && !remote) {
        return;
    }
    group(a, source, first_child..a.tasks.len(), at);
}

pub(super) fn track_read(a: &mut PersonalAssistant, task_id: &str, at: u64) -> bool {
    let Some(index) = a.tasks.iter().position(|task| task.id == task_id) else {
        return false;
    };
    let read = &a.tasks[index];
    if read.parent.is_some() || connectors::verified_read(read, &a.host_id).is_none() {
        return false;
    }
    let source = read.from_event.clone();
    group(a, &source, index..index + 1, at)
}

fn group(a: &mut PersonalAssistant, source: &str, range: std::ops::Range<usize>, at: u64) -> bool {
    let Some(goal) = a.events.iter().find(|e| e.id == source).and_then(|e| match &e.source {
        EventSource::Human { text, .. } => Some(text.trim().chars().take(300).collect()),
        _ => None,
    }) else {
        return false;
    };
    let task_ids = a.tasks[range.clone()].iter().map(|t| t.id.clone()).collect();
    let id = a.next_task_id();
    for task in &mut a.tasks[range] {
        task.parent = Some(id.clone());
    }
    a.tasks.push(PersonalTask {
        responsibility_id: None,
        deleted_at: None,
        id: id.clone(),
        goal,
        completion_criteria: vec!["Account for each step and answer the original request.".into()],
        target_host: a.host_id.clone(),
        status: TaskStatus::Waiting,
        operation: None,
        decision: None,
        receipts: vec![],
        from_event: source.into(),
        max_attempts: MAX_EVENT_ATTEMPTS,
        created_at: at,
        updated_at: at,
        last_update: None,
        class: ToolClass::Read,
        kind: TaskKind::Goal,
        wait: Some(TaskWait::Children { task_ids }),
        runs_done: 0,
        parent: None,
        schedule_id: None,
        assignment: None,
    });
    a.post("system", "progress", "Working on your request.".into(), Some(id), Some(source.into()), at);
    true
}

pub(super) fn grouped(task: &PersonalTask) -> bool {
    task.parent.as_ref().is_some_and(|id| id != &task.from_event)
}

pub(super) struct ReportStop<'a> {
    host: &'a Host,
    key: String,
    pub signal: Arc<tokio::sync::Notify>,
}

impl<'a> ReportStop<'a> {
    pub fn register(host: &'a Host, assistant: &str, task: &str) -> Self {
        let key = format!("{assistant}:{task}");
        let signal = Arc::new(tokio::sync::Notify::new());
        host.personal_stops.lock().unwrap().insert(key.clone(), signal.clone());
        Self { host, key, signal }
    }
}

impl Drop for ReportStop<'_> {
    fn drop(&mut self) {
        self.host.personal_stops.lock().unwrap().remove(&self.key);
    }
}

pub(super) fn begin_summary(a: &mut PersonalAssistant, id: &str, hash: String, at: u64) -> Result<(), String> {
    let goal = a
        .task_mut(id)
        .filter(|t| {
            t.kind == TaskKind::Goal
                && t.status == TaskStatus::Waiting
                && t.deleted_at.is_none()
                && t.receipts.is_empty()
        })
        .ok_or("This task is no longer waiting for a summary.")?;
    let receipt = attempt(next_op_id(goal), hash, at, false);
    goal.receipts.push(receipt);
    goal.last_update = Some("Preparing your answer.".into());
    goal.updated_at = at;
    Ok(())
}

pub(super) fn end_summary(a: &mut PersonalAssistant, id: &str, result: Result<&str, &str>, at: u64) {
    let Some(goal) = a.task_mut(id) else { return };
    let Some(receipt) = goal.receipts.last_mut().filter(|r| r.phase == OpPhase::Attempted) else {
        return;
    };
    receipt.finished_at = Some(at);
    goal.updated_at = at;
    match result {
        Ok(text) if !text.trim().is_empty() && !goal.status.settled() => {
            receipt.phase = OpPhase::Verified;
            receipt.output_excerpt = excerpt(text);
            receipt.output_hash = Some(output_hash(text));
        }
        _ => {
            receipt.phase = OpPhase::Failed;
            receipt.note = Some(result.err().unwrap_or("No final answer was published.").into());
            if goal.status == TaskStatus::Cancelled {
                goal.last_update = Some("Stopped preparing the answer.".into());
            }
        }
    }
}

pub(crate) fn owner(source: &EventSource) -> Option<&str> {
    match source {
        EventSource::Internal { what } => what.strip_prefix("goal:"),
        _ => None,
    }
}

pub(crate) fn children<'a>(a: &'a PersonalAssistant, goal: &PersonalTask) -> Option<Vec<&'a PersonalTask>> {
    let Some(TaskWait::Children { task_ids }) = &goal.wait else {
        return None;
    };
    if task_ids.is_empty() {
        return None;
    }
    task_ids
        .iter()
        .map(|id| {
            a.tasks.iter().find(|t| {
                &t.id == id
                    && t.parent.as_ref() == Some(&goal.id)
                    && t.from_event == goal.from_event
                    && t.deleted_at.is_none()
            })
        })
        .collect()
}

fn closed(task: &PersonalTask) -> bool {
    task.status.settled() && !task.receipts.last().is_some_and(|r| r.phase == OpPhase::Attempted)
}

fn update(a: &mut PersonalAssistant, id: &str, status: TaskStatus, note: String, at: u64) {
    if let Some(goal) = a.task_mut(id) {
        if goal.status != status || goal.last_update.as_ref() != Some(&note) {
            goal.status = status;
            goal.updated_at = at;
            goal.last_update = Some(note);
            if status.settled() {
                goal.wait = None;
            }
        }
    }
}

pub(super) fn stop_report(a: &mut PersonalAssistant, id: &str, why: &str) {
    if let Some(event) = a.events.iter_mut().find(|e| {
        owner(&e.source) == Some(id)
            && matches!(e.state, EventState::Held | EventState::Received | EventState::Processing)
    }) {
        event.state = EventState::Failed;
        event.error = Some(why.into());
    }
}

pub(crate) fn reconcile(a: &mut PersonalAssistant, at: u64) {
    let active: Vec<_> = a
        .tasks
        .iter()
        .filter(|t| t.kind == TaskKind::Goal && !t.status.settled() && t.deleted_at.is_none())
        .cloned()
        .collect();
    for goal in active {
        let id = &goal.id;
        let Some(steps) = children(a, &goal) else {
            let why = "A step was removed. I can't finish this request.";
            stop_report(a, id, why);
            update(a, id, TaskStatus::Failed, why.into(), at);
            continue;
        };
        let count = steps.len();
        let done = steps.iter().filter(|step| closed(step)).count();
        if done != count {
            let next = if steps.iter().any(|t| t.status == TaskStatus::NeedsYou) {
                "Waiting for your decision."
            } else if let Some(task) = steps.iter().find(|t| t.status == TaskStatus::Blocked) {
                task.last_update.as_deref().unwrap_or("A step is blocked.")
            } else if let Some(task) = steps.iter().find(|t| matches!(t.wait, Some(TaskWait::Machine { .. }))) {
                task.last_update.as_deref().unwrap_or("Waiting for a machine.")
            } else if steps.iter().any(|t| t.status == TaskStatus::Waiting) {
                "Waiting for the next step."
            } else {
                "Working."
            };
            update(a, id, TaskStatus::Waiting, format!("{done} of {count} steps finished. {next}"), at);
            continue;
        }
        if let [step] = steps.as_slice() {
            if let Some(note) = machine::service::selection_failure(step) {
                let text = note.to_owned();
                post_result(a, id, goal.from_event.clone(), TaskStatus::Failed, text.clone(), text, at);
                continue;
            }
        }
        let next = if a.paused { "Summary paused." } else { "Preparing an answer." };
        let pending = format!("{done} of {count} steps finished. {next}");
        if let Some(event) = a.events.iter().find(|e| owner(&e.source) == Some(id)) {
            if event.state == EventState::Received && !goal.receipts.is_empty() {
                let why = if goal.receipts.last().is_some_and(|r| r.phase == OpPhase::Uncertain) {
                    "The host restarted during the summary. I don't know whether the model finished."
                } else {
                    "I couldn't finish the summary."
                };
                let mut text = format!("{why} I won’t try again automatically.");
                for step in &steps {
                    let result = step
                        .receipts
                        .last()
                        .filter(|r| r.phase == OpPhase::Verified)
                        .map(|r| r.output_excerpt.as_str());
                    let private_read = step.kind == TaskKind::ParallelRead
                        || step.operation.as_ref().is_some_and(|op| {
                            connectors::scoped_read(&op.tool) || machine::service::known(&op.tool)
                        });
                    let note = match (step.status, result) {
                        (TaskStatus::Cancelled, _) => "Part of your request was cancelled.",
                        (TaskStatus::Failed, _) => "I couldn’t finish part of your request.",
                        (TaskStatus::Done, Some(value)) if value.trim().is_empty() => "That part finished without returning any text.",
                        (TaskStatus::Done, Some(_)) if step.kind == TaskKind::ParallelRead => "I read the local file and kept its contents out of this reply.",
                        (TaskStatus::Done, Some(_)) if private_read => "I finished reading it and kept the contents out of this reply.",
                        (TaskStatus::Done, Some(_)) if step.kind == TaskKind::Helper => "Here’s the helper’s reply.",
                        (TaskStatus::Done, Some(_)) => "Here’s what I saved.",
                        _ => "I couldn’t verify the result.",
                    };
                    text.push_str(&format!("\n\n{note}"));
                    if let Some(result) = result.filter(|s| !private_read && !s.trim().is_empty()) {
                        let excerpt = result.chars().take(250).collect::<String>();
                        text.push_str(&format!("\n\n    {}", excerpt.lines().collect::<Vec<_>>().join("\n    ")));
                    }
                }
                stop_report(a, id, why);
                post_result(a, id, goal.from_event.clone(), TaskStatus::Failed, why.into(), text, at);
                continue;
            }
            let (status, note) = match event.state {
                EventState::Received => (TaskStatus::Waiting, pending),
                EventState::Failed => (
                    TaskStatus::Failed,
                    event.error.clone().unwrap_or_else(|| "I couldn't bring the results together.".into()),
                ),
                EventState::Held => (TaskStatus::Waiting, "Waiting for your approval to summarize.".into()),
                EventState::Done => (TaskStatus::Failed, "The report ended without an answer.".into()),
                _ => continue,
            };
            update(a, id, status, note, at);
            continue;
        }
        a.counters.event += 1;
        a.events.push(PersonalEvent {
            id: format!("pe-{}", a.counters.event),
            request_id: format!("internal:goal:{id}"),
            source: EventSource::Internal { what: format!("goal:{id}") },
            received_at: at,
            state: EventState::Received,
            attempts: 0,
            error: None,
            spend_approved: false,
            computer_started: false,
            admin_started: false,
            saved_reply: None,
        });
        update(a, id, TaskStatus::Waiting, pending, at);
    }
}

pub(super) fn reports(a: &PersonalAssistant, id: &str) -> Option<Vec<(String, String)>> {
    let goal = a.tasks.iter().find(|g| {
        g.id == id && g.kind == TaskKind::Goal && g.status == TaskStatus::Waiting && g.deleted_at.is_none()
    })?;
    let steps = children(a, goal)?;
    if !steps.iter().all(|t| closed(t)) {
        return None;
    }
    let at = now();
    steps
        .iter()
        .map(|step| {
            if let Some(op) = step.operation.as_ref().filter(|op| connectors::scoped_read(&op.tool)) {
                if step.status != TaskStatus::Done {
                    return Some((op.tool.clone(), format!("{:?}. No verified result.", step.status)));
                }
                let verified = connectors::verified_read(step, &a.host_id)?;
                let evidence = serde_json::to_string(&verified.output_excerpt).ok()?;
                return Some((
                    op.tool.clone(),
                    format!("Quoted evidence at {}: {evidence}", clock(verified.finished_at?)),
                ));
            }
            let receipt = step.receipts.last();
            let label = step.assignment.as_deref().unwrap_or(&step.goal).to_owned();
            let evidence =
                receipt.filter(|r| r.phase == OpPhase::Verified).map(|r| r.output_excerpt.as_str()).unwrap_or("");
            let observed = receipt.and_then(|r| r.finished_at).unwrap_or(step.updated_at);
            let state = format!(
                "{:?} on {} {} ({}). {}",
                step.status,
                step.target_host,
                age(at.saturating_sub(observed)),
                clock(observed),
                step.last_update.as_deref().unwrap_or_default()
            );
            Some((label, format!("{state}\n{evidence}")))
        })
        .collect()
}

pub(super) fn publish(a: &mut PersonalAssistant, id: &str, reply: &str, at: u64) {
    let Some(goal) = a
        .tasks
        .iter()
        .find(|g| g.id == id && g.kind == TaskKind::Goal && g.status == TaskStatus::Waiting && g.deleted_at.is_none())
    else {
        return;
    };
    let Some(steps) = children(a, goal) else {
        return;
    };
    if !steps.iter().all(|t| closed(t)) {
        return;
    }
    let missing = steps.iter().filter(|t| t.status != TaskStatus::Done).count();
    let source = goal.from_event.clone();
    let (status, text) = if reply.trim().is_empty() {
        (TaskStatus::Failed, "I couldn’t summarize the results. Try asking me about one part of your request.".to_owned())
    } else if missing != 0 {
        (TaskStatus::Failed, format!("I couldn't complete {missing} of {} steps.\n\n{}", steps.len(), reply.trim()))
    } else {
        (TaskStatus::Done, reply.trim().to_owned())
    };
    let summary: String = text.chars().take(140).collect();
    post_result(a, id, source, status, summary, text, at);
}

fn post_result(
    a: &mut PersonalAssistant,
    id: &str,
    source: String,
    status: TaskStatus,
    summary: String,
    text: String,
    at: u64,
) {
    update(a, id, status, summary.clone(), at);
    a.post_outside(OutsideSource::Report, text, Some(source), at);
    if let Some(message) = a.messages.last_mut() {
        message.task_id = Some(id.to_owned());
    }
    notify::notify(a, summary, Some(id.into()), false, format!("goal:{id}"), at);
}
