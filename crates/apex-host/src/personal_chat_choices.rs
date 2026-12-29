use super::*;

pub(super) struct Choice {
    pub(super) target: ChatReplyTarget,
    pub(super) label: String,
    pub(super) text: String,
    source: String,
    rows: Vec<String>,
    parent: Option<String>,
}

impl Choice {
    pub(super) fn covers_open(&self, a: &PersonalAssistant) -> bool {
        let open_tasks = a
            .tasks
            .iter()
            .filter(|t| {
                t.deleted_at.is_none()
                    && t.status == TaskStatus::NeedsYou
                    && t.decision.as_ref().is_some_and(|d| d.status == DecisionStatus::Open)
            })
            .count();
        let schedules = a
            .schedules
            .iter()
            .filter(|s| {
                s.status == ScheduleStatus::Proposed
                    && !s.paused
                    && s.decision.as_ref().is_some_and(|d| d.status == DecisionStatus::Open)
            })
            .count();
        self.rows.len() == open_tasks + schedules
    }
    pub(super) fn reviewed(&self) -> String {
        format!(
            "reviewed:{}",
            fingerprint(&(&self.target, &self.text, &self.rows, &self.source))
        )
    }

    pub(super) fn ongoing(&self) -> String {
        format!("working:{}", fingerprint(&(&self.parent, &self.source)))
    }

    pub(super) fn tracks(&self, last: &PersonalMessage) -> bool {
        last.role != "human"
            && last.card.is_none()
            && (last.event_id.as_ref() == Some(&self.source)
                || last.task_id.as_ref().is_some_and(|id| self.rows.contains(id)))
    }

    pub(super) fn contains(&self, a: &PersonalAssistant, d: &ChatDecision) -> bool {
        let DecisionSubject::Task { task_id } = &d.subject else {
            return false;
        };
        a.tasks
            .iter()
            .find(|t| t.id == *task_id)
            .is_some_and(|t| t.from_event == self.source && self.rows.contains(task_id))
    }

    pub(super) fn at_end(&self, a: &PersonalAssistant) -> Option<ChatPrompt> {
        let last = latest(a)?;
        if a.messages.iter().rev().find(|m| m.role == "human")?.event_id.as_ref() != Some(&self.source) {
            return None;
        }
        let progress = last.role == "system"
            && last.kind == "progress"
            && self.parent.is_some()
            && last.task_id == self.parent
            && last.event_id.as_ref() == Some(&self.source);
        let end = a.messages.len() - usize::from(progress);
        let prompts = a.messages.get(end.checked_sub(self.rows.len())?..end)?;
        if !prompts.iter().map(|m| &m.id).eq(&self.rows) {
            return None;
        }
        Some(ChatPrompt {
            message_id: last.id.clone(),
            text: self.text.clone(),
            replaces: self.rows.iter().filter(|id| **id != last.id).cloned().collect(),
        })
    }
}

impl ChatDecision {
    pub(super) fn kind(&self, a: &PersonalAssistant) -> Option<DecisionKind> {
        match &self.subject {
            DecisionSubject::Task { task_id } => a
                .tasks
                .iter()
                .find(|t| t.id == *task_id)?
                .decision
                .as_ref()
                .map(|d| d.kind),
            DecisionSubject::Schedule { .. } => Some(DecisionKind::Schedule),
        }
    }

    fn checked(a: &PersonalAssistant, subject: DecisionSubject, d: &PendingDecision) -> Option<Self> {
        subject.validate(a, d.opened_at, &d.id, &d.params_hash).ok()?;
        Some(Self {
            subject,
            decision_id: d.id.clone(),
            params_hash: d.params_hash.clone(),
            expected_opened_at: d.opened_at,
        })
    }

    pub(super) fn once(&self, a: &PersonalAssistant) -> bool {
        let DecisionSubject::Task { task_id } = &self.subject else {
            return false;
        };
        a.tasks
            .iter()
            .find(|t| t.id == *task_id)
            .and_then(|t| t.operation.as_ref())
            .is_some_and(|op| op.plan.as_ref().is_none_or(|p| p.every_ms.is_none()))
    }
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).expect("strings have a JSON representation")
}

fn command(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty() && arg.bytes().all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c)) {
                arg.clone()
            } else {
                quoted(arg)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn message<'a>(a: &'a PersonalAssistant, opened: u64, task: Option<&str>) -> Option<&'a PersonalMessage> {
    a.messages.iter().rev().find(|m| {
        m.role == "system"
            && m.kind == "approval"
            && m.at == opened
            && m.at > a.conversation_from
            && m.task_id.as_deref() == task
            && m.card.is_none()
            && m.outside.is_none()
            && m.legacy.is_none()
    })
}

fn visible(a: &PersonalAssistant, task: &PersonalTask) -> bool {
    task.deleted_at.is_none()
        && task.created_at > a.conversation_from
        && !task.status.settled()
        && !a.messages.iter().any(|m| {
            m.role == "human"
                && m.event_id.as_ref() == Some(&task.from_event)
                && (m.legacy.is_some() || m.at <= a.conversation_from)
        })
}

fn parent<'a>(a: &'a PersonalAssistant, task: &PersonalTask) -> Option<&'a PersonalTask> {
    let id = task.parent.as_ref()?;
    a.tasks.iter().find(|g| {
        g.id == *id
            && g.kind == TaskKind::Goal
            && visible(a, g)
            && g.target_host == a.host_id
            && long_work::children(a, g).is_some_and(|steps| steps.iter().any(|s| s.id == task.id))
    })
}

fn file(a: &PersonalAssistant, task: &PersonalTask) -> Option<String> {
    let op = task.operation.as_ref()?;
    if op.plan.is_some() || task.class != ToolClass::Read || op.host != task.target_host {
        return None;
    }
    if op.tool == "machine.read" {
        let link = a.machines.iter().find(|m| m.host_id == op.host && m.folder == op.cwd)?;
        if service::refusal(a, &op.host, &op.tool, &op.argv, false).is_some()
            || !matches!(link.name.as_str(), "Mac" | "PC")
            || service::target(a, &link.name).ok()?.0 != link.host_id
        {
            return None;
        }
        return Some(format!(
            "up to 4 KB from {} in the approved folder on your {}",
            quoted(&op.argv[0]),
            link.name
        ));
    }
    if task.kind == TaskKind::ParallelRead && worker::bounded_file_read(a, op) {
        return Some(format!(
            "{} in {} on the computer hosting me",
            quoted(&op.argv[1]),
            quoted(&op.cwd)
        ));
    }
    None
}

fn task_request(a: &PersonalAssistant, task: &PersonalTask, at: u64) -> Option<Choice> {
    let d = task.decision.as_ref()?;
    let op = task.operation.as_ref()?;
    if !visible(a, task)
        || d.kind == DecisionKind::Schedule
        || op
            .plan
            .as_ref()
            .and_then(|p| p.deadline_at)
            .is_some_and(|deadline| deadline <= at)
        || (matches!(op.tool.as_str(), "computer.reply" | "model.summary" | "model.reply")
            && !a
                .events
                .iter()
                .any(|e| e.id == task.from_event && e.state == EventState::Held))
    {
        return None;
    }
    let trigger = message(a, d.opened_at, Some(&task.id))?;
    if trigger.event_id.as_ref().is_some_and(|id| id != &task.from_event) {
        return None;
    }
    let decision = ChatDecision::checked(
        a,
        DecisionSubject::Task {
            task_id: task.id.clone(),
        },
        d,
    )?;
    let root = parent(a, task);
    if task.parent.is_some()
        && task.parent.as_ref() != Some(&task.from_event)
        && root.is_none()
        && !matches!(op.tool.as_str(), "model.summary" | "model.reply" | "computer.reply")
    {
        return None;
    }
    let (label, mut text) = if d.kind == DecisionKind::HandOff {
        (
            "Finish a step yourself".into(),
            format!("{} Say “I did it” when it’s done, or “skip” to leave it out.", d.prompt),
        )
    } else if let Some(file) = file(a, task) {
        (format!("Read {file}"), format!("May I read {file} once?"))
    } else if service::known(&op.tool) {
        if op.tool == "machine.read" || service::refusal(a, &op.host, &op.tool, &op.argv, op.plan.is_some()).is_some() {
            return None;
        }
        let link = a.machines.iter().find(|m| m.host_id == op.host && m.folder == op.cwd)?;
        if service::target(a, &link.name).ok()?.0 != op.host {
            return None;
        }
        (
            format!("Use the approved connection to your {}", link.name),
            d.prompt.clone(),
        )
    } else if op.host != a.host_id {
        return None;
    } else if op.tool == "computer.reply" {
        let original = a.messages.iter().find(|m| {
            m.role == "human"
                && m.at > a.conversation_from
                && m.legacy.is_none()
                && m.outside.is_none()
                && m.event_id.as_ref() == Some(&task.from_event)
        })?;
        let request = quoted(&original.text);
        (
            format!(
                "Use computer tools for {}",
                quoted(&original.text.chars().take(100).collect::<String>())
            ),
            format!("You asked me, {request}\n{}", d.prompt),
        )
    } else if matches!(op.tool.as_str(), worker::rooms::DELETE | worker::rooms::DELETE_MANY) {
        let text = if op.tool == worker::rooms::DELETE_MANY && d.kind == DecisionKind::Approve {
            d.prompt.clone()
        } else {
            format!(
                "Permanently delete these threads on the computer hosting me? This cannot be undone.\n{}",
                command(&op.argv)
            )
        };
        ("Permanently delete threads".into(), text)
    } else if op.tool == worker::COMMAND_TOOL {
        let cmd = command(&op.argv);
        let mut text = format!("May I run {cmd} in {} on the computer hosting me?", quoted(&op.cwd));
        if let Some(plan) = &op.plan {
            text.push_str(&format!(" This {}.", worker::describe_plan(a, plan)));
        }
        (format!("Run {cmd}"), text)
    } else {
        let label = match op.tool.as_str() {
            "sandbox.send" => "Send a copy to the local sandbox",
            "sandbox.draft" => "Save a sandbox draft",
            "document.read" => "Read a public document",
            "model.reply" | "model.summary" | "model.helper" => "Approve the cost of a reply",
            _ => "Review an action",
        };
        let text = if matches!(op.tool.as_str(), "sandbox.send" | "sandbox.draft" | "document.read")
            || d.kind == DecisionKind::Spend
        {
            d.prompt.clone()
        } else {
            format!(
                "May I use {} on the computer hosting me with these exact arguments?\n{}",
                op.tool,
                command(&op.argv)
            )
        };
        (label.into(), text)
    };
    if d.kind == DecisionKind::Uncertain {
        text = format!("I can’t tell whether this already ran. Repeating it could have the same effect twice. {text} Say “run again” to repeat it or “no” to leave it alone.");
    }
    if text.is_empty() || text.len() > MAX_TEXT_BYTES {
        return None;
    }
    Some(Choice {
        target: ChatReplyTarget::Decisions {
            decisions: vec![decision],
        },
        label,
        text,
        source: task.from_event.clone(),
        rows: vec![trigger.id.clone()],
        parent: root.map(|g| g.id.clone()),
    })
}

fn schedule_request(a: &PersonalAssistant, s: &Schedule) -> Option<Choice> {
    let d = s.decision.as_ref()?;
    if d.kind != DecisionKind::Schedule || s.created_at <= a.conversation_from {
        return None;
    }
    let trigger = message(a, d.opened_at, None)?;
    if s.approval_message_id.as_ref() != Some(&trigger.id) {
        return None;
    }
    let subject = DecisionSubject::Schedule {
        schedule_id: s.id.clone(),
        every_ms: s.every_ms,
        daily_at: s.daily_at.clone(),
        timezone: a.timezone.clone(),
    };
    let decision = ChatDecision::checked(a, subject, d)?;
    let when = match (&s.daily_at, s.every_ms) {
        (Some(time), None) => format!("every day at {time} ({})", a.timezone),
        (None, Some(ms)) if ms > 0 && ms % 60_000 == 0 => format!("every {} minutes", ms / 60_000),
        _ => return None,
    };
    let cmd = command(&s.argv);
    let text = format!(
        "May I run {cmd} in {} on the computer hosting me {when}? This approves every run until you cancel.",
        quoted(a.allowed_folders.first()?)
    );
    if text.len() > MAX_TEXT_BYTES {
        return None;
    }
    Some(Choice {
        target: ChatReplyTarget::Decisions {
            decisions: vec![decision],
        },
        label: format!("Run {cmd} {when}"),
        text,
        source: trigger.event_id.clone()?,
        rows: vec![trigger.id.clone()],
        parent: None,
    })
}

pub(super) fn approvals(a: &PersonalAssistant, at: u64) -> Vec<Choice> {
    let mut items = vec![];
    let mut grouped = std::collections::HashSet::new();
    for task in a
        .tasks
        .iter()
        .filter(|t| t.status == TaskStatus::NeedsYou && t.deleted_at.is_none())
    {
        if grouped.contains(&task.id) {
            continue;
        }
        let Some(mut one) = task_request(a, task, at) else {
            continue;
        };
        if let Some(goal) = parent(a, task) {
            if let Some(pair) = two_reads(a, goal, at) {
                for step in long_work::children(a, goal).unwrap() {
                    grouped.insert(step.id.clone());
                }
                one = pair;
            }
        }
        items.push(one);
    }
    items.extend(
        a.schedules
            .iter()
            .filter(|s| s.status == ScheduleStatus::Proposed && !s.paused)
            .filter_map(|s| schedule_request(a, s)),
    );
    items
}

fn two_reads(a: &PersonalAssistant, goal: &PersonalTask, at: u64) -> Option<Choice> {
    let children = long_work::children(a, goal)?;
    let [first, second] = children.as_slice() else {
        return None;
    };
    if first.id == second.id
        || !children
            .iter()
            .all(|t| t.decision.as_ref().is_some_and(|d| d.kind == DecisionKind::Approve))
    {
        return None;
    }
    let files = format!("{} and {}", file(a, first)?, file(a, second)?);
    let mut one = task_request(a, first, at)?;
    let two = task_request(a, second, at)?;
    let (ChatReplyTarget::Decisions { decisions }, ChatReplyTarget::Decisions { decisions: other }) =
        (&mut one.target, two.target)
    else {
        return None;
    };
    decisions.extend(other);
    one.rows.extend(two.rows);
    one.label = format!("Read {files}");
    one.text = format!("I need to read {files}. May I read both once?");
    Some(one)
}

pub(super) fn work(a: &PersonalAssistant) -> Vec<Choice> {
    a.tasks
        .iter()
        .filter(|t| t.parent.is_none() && visible(a, t))
        .filter_map(|root| {
            let mut rows = vec![root.id.clone()];
            if root.kind == TaskKind::Goal {
                if root.target_host != a.host_id {
                    return None;
                }
                rows.extend(long_work::children(a, root)?.into_iter().map(|step| step.id.clone()));
            }
            let message = a.messages.iter().find(|m| {
                m.at > a.conversation_from
                    && m.legacy.is_none()
                    && m.role == "human"
                    && m.event_id.as_ref() == Some(&root.from_event)
            })?;
            let label = quoted(&message.text.lines().next()?.chars().take(120).collect::<String>());
            let status = match root.status {
                TaskStatus::NeedsYou => "I’m waiting for your approval",
                TaskStatus::Blocked => "I’m blocked",
                TaskStatus::Waiting => "I’m waiting for the next step",
                TaskStatus::Queued => "I haven’t started yet",
                _ => "I’m working on it",
            };
            let text = format!("You asked me, {label} {status}. Say “stop” if you want me to stop.");
            Some(Choice {
                target: ChatReplyTarget::Cancel {
                    task_id: root.id.clone(),
                    expected_from_event: root.from_event.clone(),
                    expected_updated_at: root.updated_at,
                },
                label,
                text,
                source: root.from_event.clone(),
                rows,
                parent: Some(root.id.clone()),
            })
        })
        .collect()
}
