use super::*;

pub(super) const DRAFT: &str = "sandbox.draft";
pub(super) const SEND: &str = "sandbox.send";
pub(super) const TOOLS: &[(&str, &str)] =
    &[(DRAFT, "[to,subject,body] local draft only"), (SEND, "[draft task ID] review once, local sandbox only")];
const RECEIPTS: &str = "sandboxMailReceipts";
const INVALID_DRAFT: &str = "Choose an existing, unchanged draft on this assistant.";
const ALREADY_SENT: &str = "The local sandbox has already accepted this draft. No second copy was made.";

pub(super) fn known(tool: &str) -> bool {
    matches!(tool, DRAFT | SEND)
}

fn fields(argv: &[String]) -> Result<(&str, &str, &str), String> {
    let [to, subject, body] = argv else {
        return Err("A sandbox draft needs one address, a subject and a message.".into());
    };
    let address = to.split_once('@').is_some_and(|(user, domain)| {
        !user.is_empty()
            && !domain.is_empty()
            && domain.contains('.')
            && !domain.contains('@')
            && to.bytes().all(|c| c.is_ascii_alphanumeric() || b".+-_@".contains(&c))
    });
    if !address
        || subject.trim().is_empty()
        || body.trim().is_empty()
        || subject.chars().any(char::is_control)
        || body.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        || subject.chars().chain(body.chars()).any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err("Use a single email address and plain, visible subject and message text.".into());
    }
    Ok((to, subject, body))
}

fn draft<'a>(a: &'a PersonalAssistant, id: &str) -> Result<&'a OperationSpec, String> {
    let task = a
        .tasks
        .iter()
        .find(|t| t.id == id && t.status == TaskStatus::Done && t.deleted_at.is_none())
        .ok_or(INVALID_DRAFT)?;
    let op = task
        .operation
        .as_ref()
        .filter(|op| op.tool == DRAFT && op.host == a.host_id && op.plan.is_none())
        .ok_or(INVALID_DRAFT)?;
    if !task.receipts.last().is_some_and(|r| r.phase == OpPhase::Verified && r.params_hash == op.hash()) {
        return Err(INVALID_DRAFT.into());
    }
    fields(&op.argv)?;
    Ok(op)
}

pub(super) fn prepare(a: &PersonalAssistant, op: &mut OperationSpec) -> Result<(), String> {
    if op.host != a.host_id || op.plan.is_some() {
        return Err("Sandbox mail only supports one immediate step on this assistant's host.".into());
    }
    if op.tool == SEND {
        let [id] = op.argv.as_slice() else { return Err("Choose the ID of one saved sandbox draft.".into()) };
        if receipt(a, id)?.is_some() {
            return Err(ALREADY_SENT.into());
        }
        let saved = draft(a, id)?;
        op.argv.extend_from_slice(&saved.argv);
    } else {
        fields(&op.argv)?;
    }
    Ok(())
}

pub(super) fn prompt(op: &OperationSpec) -> Option<String> {
    let (action, args) = match op.tool.as_str() {
        DRAFT => ("Save a sandbox draft?", op.argv.as_slice()),
        SEND => ("Send this exact draft to the local sandbox?", op.argv.get(1..)?),
        _ => return None,
    };
    let (to, subject, body) = fields(args).ok()?;
    Some(format!(
        "{action} This stays on this host. No external email will be sent.\n\nTo: {to}\nSubject: {subject}\n\n{body}"
    ))
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    host_id: String,
    assistant_id: String,
    task_id: String,
    op_id: String,
    params_hash: String,
    accepted_at: u64,
}

fn receipt(a: &PersonalAssistant, id: &str) -> Result<Option<Delivery>, String> {
    let Some(receipts) = a.extra.get(RECEIPTS) else { return Ok(None) };
    let map = receipts.as_object().ok_or("The sandbox mailbox is unavailable. Check the saved task.")?;
    map.get(id)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| "The sandbox receipt is unreadable. Check the saved task before trying again.".into())
}

fn authorized(a: &PersonalAssistant, task: &PersonalTask, op_id: &str, op: &OperationSpec) -> Result<(), String> {
    let refused = "This sandbox approval is no longer valid. Review the exact draft again.";
    if task.status != TaskStatus::Running
        || task.deleted_at.is_some()
        || op.host != a.host_id
        || task.target_host != op.host
        || task.operation.as_ref() != Some(op)
        || task.schedule_id.is_some()
        || op.plan.is_some()
        || a.paused
        || a.archived_at.is_some()
        || !task
            .receipts
            .last()
            .is_some_and(|r| r.op_id == op_id && r.phase == OpPhase::Attempted && r.params_hash == op.hash())
    {
        return Err(refused.into());
    }
    let decision = task
        .decision
        .as_ref()
        .filter(|d| {
            d.kind == DecisionKind::Approve && d.status == DecisionStatus::Approved && d.params_hash == op.hash()
        })
        .ok_or(refused)?;
    let marker = decision.decided_by_event.as_deref().ok_or(refused)?;
    crate::personal::permissions::validate_marker(a, task, marker)?;
    match gateway::gate(a, task, None) {
        gateway::Gate::Run(_) if op.tool == DRAFT => {}
        gateway::Gate::Ask | gateway::Gate::Run(_) if reviewed_once(a, decision) => {}
        _ => return Err(refused.into()),
    }
    if op.tool == SEND {
        let Some((id, payload)) = op.argv.split_first() else { return Err(INVALID_DRAFT.into()) };
        if draft(a, id)?.argv != payload {
            return Err(INVALID_DRAFT.into());
        }
        if receipt(a, id)?.is_some() {
            return Err(ALREADY_SENT.into());
        }
    } else {
        fields(&op.argv)?;
    }
    Ok(())
}

pub(super) fn accept(
    a: &mut PersonalAssistant,
    task_id: &str,
    op_id: &str,
    op: &OperationSpec,
    at: u64,
) -> Result<(), String> {
    let task = a.tasks.iter().find(|t| t.id == task_id).ok_or("This sandbox task no longer exists.")?;
    authorized(a, task, op_id, op)?;
    if op.tool == SEND {
        let delivery = Delivery {
            assistant_id: a.id.clone(),
            host_id: a.host_id.clone(),
            task_id: task_id.into(),
            op_id: op_id.into(),
            params_hash: op.hash(),
            accepted_at: at,
        };
        let receipts = a
            .extra
            .entry(RECEIPTS)
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or("The sandbox mailbox is unavailable.")?;
        let retained: HashSet<_> = a.tasks.iter().map(|t| t.id.as_str()).collect();
        receipts.retain(|id, receipt| {
            retained.contains(id.as_str()) || receipt["taskId"].as_str().is_some_and(|id| retained.contains(id))
        });
        receipts.insert(op.argv[0].clone(), serde_json::to_value(delivery).map_err(|e| e.to_string())?);
    }
    Ok(())
}

fn outcome(a: &PersonalAssistant, task: &PersonalTask, op_id: &str, op: &OperationSpec) -> Result<ToolRun, String> {
    let draft_id = op.argv.first().ok_or(INVALID_DRAFT)?;
    let Some(proof) = receipt(a, draft_id)? else {
        return Err("Interrupted before the sandbox accepted the draft. No copy was sent.".into());
    };
    if proof.task_id != task.id
        || proof.op_id != op_id
        || proof.params_hash != op.hash()
        || proof.host_id != a.host_id
        || proof.assistant_id != a.id
    {
        return Err("No matching sandbox receipt. Check the saved task before trying again.".into());
    }
    Ok(ToolRun {
        exit_code: 0,
        output: format!("Local sandbox accepted draft {draft_id}. Receipt {op_id}. No external email was sent."),
    })
}

pub(super) fn settle(a: &mut PersonalAssistant, id: &str, at: u64) {
    let Some(task) = a.tasks.iter().find(|t| t.id == id) else { return };
    let Some(op) = task.operation.as_ref().filter(|op| op.tool == SEND).cloned() else { return };
    let Some(receipt) = task.receipts.last().filter(|r| r.phase == OpPhase::Attempted) else { return };
    let op_id = receipt.op_id.clone();
    let result = outcome(a, task, &op_id, &op);
    let already_accepted = task.status == TaskStatus::Cancelled && result.is_ok();
    finish_run(a, id, &op_id, &op, Some(result), at);
    if already_accepted {
        if let Some(task) = a.task_mut(id) {
            task.status = TaskStatus::Done;
            task.last_update = Some(
                "The local sandbox already accepted the draft before cancellation. No external email was sent.".into(),
            );
        }
    }
}

pub(super) fn recover(a: &mut PersonalAssistant, at: u64) -> bool {
    let pending: Vec<_> = a
        .tasks
        .iter()
        .filter(|task| {
            matches!(task.status, TaskStatus::Running | TaskStatus::Cancelled)
                && task.operation.as_ref().is_some_and(|op| op.tool == SEND)
                && task.receipts.last().is_some_and(|r| r.phase == OpPhase::Attempted)
        })
        .map(|t| t.id.clone())
        .collect();
    for id in &pending {
        settle(a, id, at);
    }
    !pending.is_empty()
}

impl Host {
    pub(super) fn run_sandbox_mail(
        &self,
        owner: &str,
        id: &str,
        op_id: &str,
        op: &OperationSpec,
    ) -> Result<(), String> {
        let acknowledge = self.change_assistant(owner, |a| {
            let at = now();
            if a.tasks.iter().any(|t| t.id == id && t.status == TaskStatus::Cancelled) {
                finish_run(a, id, op_id, op, None, at);
                return Ok(false);
            }
            let result = match accept(a, id, op_id, op, at) {
                Ok(()) if op.tool == SEND => return Ok(true),
                Ok(()) => {
                    Ok(ToolRun { exit_code: 0, output: format!("Saved local draft {id}. Nothing has been sent.") })
                }
                Err(error) => Err(error),
            };
            finish_run(a, id, op_id, op, Some(result), at);
            Ok(false)
        })?;
        if acknowledge {
            self.change_assistant(owner, |a| {
                settle(a, id, now());
                Ok(())
            })?;
        }
        Ok(())
    }
}
