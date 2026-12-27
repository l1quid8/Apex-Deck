import { cancellationPending } from './alfred/taskControls.ts';
import type { AssistantTask } from './assistantTaskModel';
import { reconcileDelegatedTasks } from './assistantStatus.ts';
import { taskMessageDeleted } from './assistantTaskVisibility.ts';
import type { PersonalAssistantRecord, PersonalMessage, PersonalReceipt, PersonalTask } from './personalAssistant';

export type AssistantConversationMessage = PersonalMessage & { mixedRead?: MixedRead; taskProblem?: boolean; taskProgress?: "active" | "stopping" | "resolved" };

export function retainedConversationMessages(assistant: PersonalAssistantRecord | null | undefined, clearedAt = 0, delegated: readonly AssistantTask[] = [], taskControls = false): AssistantConversationMessage[] {
  if (!assistant) return [];
  const from = Math.max(clearedAt, assistant.conversationFrom ?? 0);
  const owner = { hostId: assistant.hostId, assistantId: assistant.id };
  const tasks = assistant.tasks ?? [];
  const purged = assistant.purgedDelegatedTaskIds ?? [];
  const jobs = reconcileDelegatedTasks(owner, delegated, assistant.deletedDelegatedTasks, purged);
  const messages = (assistant.messages ?? []).filter(message => !taskMessageDeleted(message, tasks, jobs, purged));
  const rows = assistantConversationMessages(messages, tasks, from, jobs, taskControls)
    .filter(message => message.at > from && message.kind !== 'notice');
  return taskControls ? compactMixedReads(rows, assistant) : rows;
}

type MixedRead = { waitingStep?: string; approvals: { id: string; text: string }[] };

function compactMixedReads(messages: AssistantConversationMessage[], assistant: PersonalAssistantRecord) {
  const steps = new Map<string, PersonalTask[]>();
  for (const task of assistant.tasks ?? []) {
    if (!task.parent || task.deletedAt != null) continue;
    const siblings = steps.get(task.parent) ?? [];
    siblings.push(task);
    steps.set(task.parent, siblings);
  }
  if (!steps.size) return messages;
  const requests = new Set(messages.filter(row => row.role === 'human').map(row => row.eventId));
  const reports = new Set(messages.filter(row => row.role === 'assistant').map(row => row.taskId));
  const progress = new Map(messages.filter(row => row.taskProgress).map(row => [row.taskId, row]));
  const grouped = new Map<AssistantConversationMessage, AssistantConversationMessage[]>();
  for (const goal of assistant.tasks) {
    const pair = steps.get(goal.id);
    if (goal.kind !== 'goal' || goal.deletedAt != null || !goal.fromEvent || !requests.has(goal.fromEvent) ||
      pair?.length !== 2 || pair[0].id === pair[1].id || pair.some(step => step.fromEvent !== goal.fromEvent)) continue;
    const settled = ['done', 'failed', 'cancelled'].includes(goal.status);
    const ids = goal.wait?.kind === 'children' ? goal.wait.taskIds : undefined;
    if (ids ? ids.length !== 2 || !pair.every(step => ids.includes(step.id)) : goal.wait || !settled) continue;
    const local = pair.find(step => step.kind === 'parallelRead' && step.operation?.tool === 'host.command' && step.operation.host === assistant.hostId);
    const linked = pair.find(step => step.operation?.tool === 'machine.read' || step.operation?.tool === 'machine.search');
    const op = linked?.operation;
    if (!local?.operation?.argv?.length || !linked || !op || op.host === assistant.hostId || op.argv?.length !== 1 || !op.argv[0]?.trim() ||
      !assistant.machines?.some(machine => machine.hostId === op.host && machine.service)) continue;
    const parent = progress.get(goal.id);
    if (!parent && !(settled && reports.has(goal.id))) continue;
    const waiting = linked.status === 'waiting' && linked.wait?.kind === 'machine';
    if (linked.wait?.kind === 'machine' && linked.wait.hostId !== op.host) continue;
    const receipt = local.receipts.at(-1);
    const compact = parent?.taskProgress === 'active' && goal.status === 'waiting' && waiting &&
      local.status === 'done' && receipt?.phase === 'verified' && (receipt.exitCode == null || receipt.exitCode === 0);
    const approved = pair.flatMap(step => {
      const row = progress.get(step.id);
      return row?.taskProgress === 'resolved' && step.decision?.status === 'approved' ? [row] : [];
    });
    if (!compact && approved.length !== 2) continue;
    const approvals = approved.map(row => ({ id: row.taskId!, text: row.text }));
    for (const row of approved) grouped.set(row, []);
    if (compact) grouped.set(parent, [{ ...parent, text: '1 of 2 steps finished.', mixedRead: { approvals, waitingStep: linked.id } }]);
    else grouped.set(approved[0], [{ ...approved[0], text: 'Step approvals', mixedRead: { approvals } }]);
  }
  return grouped.size ? messages.flatMap(row => grouped.get(row) ?? [row]) : messages;
}

const firstLine = (text?: string) => text?.split('\n').find(line => line.trim())?.replace(/`/g, '').trim().slice(0, 500) ?? '';

/** Summaries describe the receipt, never turn a proposed goal into a success claim. */
function verifiedOutcome(task: PersonalTask, receipt: PersonalReceipt): string {
  const operation = task.operation;
  const argv = operation?.argv ?? [];
  switch (operation?.tool) {
    case 'machine.selection': return receipt.note || 'You shared the selected TextEdit text from your Mac.';
    case 'machine.read': case 'machine.search': return receipt.note || 'The paired computer returned the requested file information.';
    case 'document.read': return 'The document reader saved a text excerpt.';
    case 'gmail.thread': return 'Read the email conversation. Its saved text is in Tasks.';
    case 'drive.metadata': return 'Read the Drive file details. They’re in Tasks.';
    case 'room.create': return argv[2] ? `Created the chat “${argv[2]}”.` : 'Created the chat.';
    case 'room.rename': return argv[1] ? `Renamed the chat to “${argv[1]}”.` : 'Renamed the chat.';
    case 'room.addParticipant': return 'Added the participant to the chat.';
    case 'room.removeParticipant': return 'Removed the participant from the chat.';
    case 'room.send': case 'room.assign': case 'room.resume': return 'Sent the message to the chat.';
    case 'room.read': return 'Read the chat. Its saved messages are in Tasks.';
    case 'room.readFile': return 'Read the file. Its contents are in Tasks.';
  }
  // Native actions already return a short outcome before any receipt metadata.
  if (operation?.tool.startsWith('room.')) return firstLine(receipt.outputExcerpt) || 'The action finished.';
  const output = receipt.outputExcerpt.trim();
  if (output && !output.includes('\n') && output.length <= 280 && !/[`{}\[\]<>]/.test(output)) return output;
  return 'The action finished. Its output is in Tasks.';
}

function cancellationProgress(task: PersonalTask, tasks: readonly PersonalTask[]) {
  const cancelled = tasks.filter(t => (t.id === task.id || t.parent === task.id) && t.status === 'cancelled');
  const last = cancelled.map(t => t.receipts.at(-1));
  if (cancellationPending(task, tasks)) {
    return { taskProgress: 'stopping' as const, text: 'Cancellation requested. Waiting for confirmation.' };
  }
  const uncertain = last.some(r => r?.phase === 'uncertain');
  const completed = cancelled.some(t => { const r = t.receipts.at(-1); return r?.phase === 'verified' && (r.finishedAt ?? 0) >= t.updatedAt; });
  return { taskProgress: 'resolved' as const, taskProblem: uncertain || completed, text: uncertain
    ? 'The host restarted during cancellation. Review the result before trying again.'
    : completed ? 'A step finished before it could be stopped. No further work will run.'
    : task.decision?.status === 'denied' ? 'Declined.' : 'Task cancelled.' };
}

/** One conversational result or decision per task. The original ledger stays in Tasks. */
export function assistantConversationMessages(messages: readonly PersonalMessage[], tasks: readonly PersonalTask[], visibleFrom = 0, delegatedTasks: readonly AssistantTask[] = [], taskControls = false): AssistantConversationMessage[] {
  const byId = new Map(tasks.filter(task => task.deletedAt == null).map(task => [task.id, task]));
  const goals = new Set(tasks.filter(t => t.kind === 'goal').map(t => t.id));
  const hidden = new Set<string>();
  if (visibleFrom) {
    const old = new Set(messages.filter(m => m.at <= visibleFrom && m.role === 'human').map(m => m.eventId));
    for (const task of tasks) {
      if ((task.kind === 'goal' || (task.parent && goals.has(task.parent)))
        && ((task.fromEvent && old.has(task.fromEvent)) || (task.createdAt && task.createdAt <= visibleFrom))) hidden.add(task.id);
    }
  }
  const visibleEvents = new Set(messages.filter(message => message.at > visibleFrom && message.eventId).map(message => message.eventId));
  const inlineStepEvents = new Set(
    messages
      .filter(message => message.at > visibleFrom && message.role === 'assistant' && (message.kind === 'chat' || message.kind === 'delegation_failed') && message.eventId && (message.stepCount ?? 0) > 0)
      .map(message => message.eventId!)
  );
  const executionLines = new Map<string, PersonalMessage[]>();
  for (const message of messages) {
    if (message.taskId && byId.has(message.taskId) && message.role !== 'human' && (message.kind === 'approval' || message.kind === 'result' || message.role === 'system')) {
      const lines = executionLines.get(message.taskId) ?? [];
      lines.push(message); executionLines.set(message.taskId, lines);
    }
  }
  const projected = new Map<string, AssistantConversationMessage>();
  const added: AssistantConversationMessage[] = [];
  for (const [id, task] of byId) {
    if (hidden.has(id)) continue;
    const lines = executionLines.get(id) ?? [];
    const latest = lines.at(-1);
    // A later failure must not resurrect a helper from a cleared conversation.
    if (!lines.some(line => line.at > visibleFrom) && !(task.fromEvent && visibleEvents.has(task.fromEvent))) continue;
    const origin: PersonalMessage = latest ?? { id: `task:${id}`, role: 'system', kind: 'update', text: '', at: task.updatedAt, taskId: id };
    if (task.status === 'needsYou' && task.decision?.status === 'open') {
      const approval = [...lines].reverse().find(line => line.kind === 'approval') ?? origin;
      const message: AssistantConversationMessage = { ...approval, kind: 'approval', text: task.decision.prompt || approval.text };
      if (latest) projected.set(approval.id, message); else added.push(message);
      continue;
    }
    const grouped = task.parent && goals.has(task.parent);
    if (taskControls || grouped || task.kind === 'goal') {
      const approval = [...lines].reverse().find(line => line.kind === 'approval');
      const show = (line: PersonalMessage, progress: Pick<AssistantConversationMessage, 'text' | 'taskProgress' | 'taskProblem'>) => {
        const message: AssistantConversationMessage = { ...line, role: 'system', kind: 'progress', ...progress };
        if (latest) projected.set(line.id, message); else added.push(message);
      };
      if (grouped && !(task.operation?.tool === 'document.read' && task.status === 'done')) {
        if (approval && task.decision && ['denied', 'approved'].includes(task.decision.status)) {
          show(approval, { taskProgress: 'resolved', text: task.decision.status === 'denied' ? 'Declined.' : 'Approved.' });
        }
        continue;
      }
      if (task.status === 'cancelled') {
        show(origin, cancellationProgress(task, tasks));
        continue;
      }
      if (task.kind === 'goal' && (task.status === 'done' || task.status === 'failed')) {
        if (task.status === 'failed' && !messages.some(m => m.role === 'assistant' && m.taskId === id && m.kind === 'chat')) {
          show(origin, { taskProgress: 'resolved', taskProblem: true, text: task.lastUpdate || 'I couldn’t finish this request.' });
        }
        continue;
      }
      if (task.wait?.kind !== 'machine' && ['queued', 'running', 'waiting', 'blocked'].includes(task.status)) {
        const status = task.status === 'running' ? 'Running.' : task.status === 'queued' ? 'Queued.' : task.lastUpdate || 'Waiting.';
        const decision = approval && task.decision?.status === 'approved' ? 'Approved. ' : '';
        show(lines.find(line => line.kind === 'progress') ?? origin, {
          taskProgress: 'active', taskProblem: task.status === 'blocked', text: decision + status,
        });
        continue;
      }
      if (approval && task.decision?.status === 'approved') {
        show(approval, { taskProgress: 'resolved', text: 'Approved.' });
      }
    }
    // Successful helpers already return their written report as an ordinary message.
    if (task.kind === 'helper' && task.status === 'done') continue;
    const receipt = task.receipts.at(-1);
    if (task.status === 'waiting' && task.wait?.kind === 'machine' && task.operation?.tool.startsWith('machine.')) continue;
    // A cost receipt records authorization consumption, before the actual provider call.
    const permissionOnly = ['model.reply', 'model.summary', 'computer.reply'].includes(task.operation?.tool ?? '');
    if (task.status === 'done' && task.decision?.status === 'approved' && (permissionOnly || task.decision.kind === 'handOff' || (!receipt && task.decision.kind === 'spend'))) continue;
    const verified = receipt?.phase === 'verified' && (receipt.exitCode === undefined || receipt.exitCode === 0);
    const problem = task.status === 'failed' || task.status === 'blocked' || receipt?.phase === 'uncertain' || (task.status === 'done' && !verified) || (task.status === 'waiting' && receipt?.phase === 'failed');
    let text: string;
    if (problem) {
      const reason = firstLine(receipt?.note) || (receipt?.phase === 'failed' || receipt?.phase === 'uncertain' ? firstLine(receipt.outputExcerpt) : '') || firstLine(task.lastUpdate);
      text = task.status === 'done' && !verified
        ? 'I couldn’t verify the outcome. Review the task before trying again.'
        : reason || 'The action couldn’t finish. Review the task for details.';
    } else if (task.status === 'done' && receipt && verified) {
      if (task.operation?.tool === 'room.read' && !task.scheduleId && task.fromEvent && inlineStepEvents.has(task.fromEvent)) continue;
      text = verifiedOutcome(task, receipt);
    }
    else continue;
    const result = [...lines].reverse().find(line => line.kind === 'result') ?? origin;
    const message: AssistantConversationMessage = { ...result, role: 'assistant', kind: 'update', text, at: Math.max(result.at, task.updatedAt), ...(problem ? { taskProblem: true } : {}) };
    if (latest) projected.set(result.id, message); else added.push(message);
  }
  const eventIds = new Set(messages.map(m => m.id));
  for (const job of delegatedTasks) {
    const source = job.lineage?.sourceEventId;
    if (!source || !visibleEvents.has(source) || job.resultData?.deletedAtMs != null) continue;
    for (const event of job.conversationEvents ?? []) {
      if (event.taskId !== job.id || event.atMs <= visibleFrom || !['milestone', 'question', 'watchdog'].includes(event.kind)) continue;
      const id = `handoff:${job.id}:${event.id}`;
      if (eventIds.has(id)) continue;
      eventIds.add(id);
      const name = event.workerId ? job.workerNames?.[event.workerId] || event.workerId : 'Worker';
      added.push({id, role:'system',kind:'update',text:`${name}: ${event.text}`,at:event.atMs,taskId:job.id,eventId:source});
    }
  }
  return [...messages.flatMap(message => {
    if (message.taskId && hidden.has(message.taskId)) return [];
    if (message.kind === 'progress' && !byId.has(message.taskId ?? '')) return [];
    if (!message.taskId || !executionLines.get(message.taskId)?.includes(message)) return [message];
    const replacement = projected.get(message.id);
    return replacement ? [replacement] : [];
  }), ...added].sort((a, b) => a.at - b.at);
}
