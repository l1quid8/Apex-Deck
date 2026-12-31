import { copyTarget } from './alfred/copyChoice.ts';
import { cancellationPending } from './alfred/taskControls.ts';
import type { AssistantTask } from './assistantTaskModel';
import { reconcileDelegatedTasks } from './assistantStatus.ts';
import { taskMessageDeleted } from './assistantTaskVisibility.ts';
import type { PersonalAssistantRecord, PersonalLane, PersonalMessage, PersonalReceipt, PersonalTask } from './personalAssistant';

export type AssistantConversationMessage = PersonalMessage & { taskProblem?: boolean; taskProgress?: "active" | "stopping" | "resolved" };

/** How to answer something Alfred asked for earlier in the chat. */
export const reviewAgain = (lane?: Pick<PersonalLane, "canAnswerWork" | "hostName"> | null) => lane?.canAnswerWork === false
  ? `Update Apex Deck on ${lane.hostName} to answer here.` : 'Ask me “What needs approval?” to review it again.';

export function retainedConversationMessages(
  assistant: PersonalAssistantRecord | null | undefined, clearedAt = 0, delegated: readonly AssistantTask[] = [], taskControls = false,
  lane?: Pick<PersonalLane, "canAnswerWork" | "workQuestion" | "hostName"> | null, canOfferCopy = false,
): AssistantConversationMessage[] {
  if (!assistant) return [];
  const from = Math.max(clearedAt, assistant.conversationFrom ?? 0);
  const owner = { hostId: assistant.hostId, assistantId: assistant.id };
  const tasks = assistant.tasks ?? [];
  const purged = assistant.purgedDelegatedTaskIds ?? [];
  const jobs = reconcileDelegatedTasks(owner, delegated, assistant.deletedDelegatedTasks, purged);
  const messages = (assistant.messages ?? []).filter(message => !taskMessageDeleted(message, tasks, jobs, purged));
  const copyTask = canOfferCopy ? copyTarget(assistant, from)?.taskId : undefined;
  const rows = assistantConversationMessages(messages, tasks, from, jobs, taskControls, assistant, copyTask)
    .filter(message => message.at > from && message.kind !== 'notice');
  const question = lane?.canAnswerWork && lane.workQuestion;
  const anchor = question && messages.find(row => row.id === question.messageId && row.at > from &&
    !row.legacy && !row.outside && !row.card && (
      (row.role === 'system' && (row.kind === 'approval' || row.kind === 'progress')) ||
      (row.role === 'assistant' && row.kind === 'chat' && row.text === (question.sourceText ?? question.text))
    ));
  if (question && anchor && !(anchor.taskId && from && clearedWork(messages, tasks, from).has(anchor.taskId))) {
    const replaced = new Set(question.replaces);
    const kept = rows.filter(row => row.id !== anchor.id && (row.role !== 'system' || (row.kind !== 'approval' && !replaced.has(row.id))));
    kept.push({ ...anchor, role: 'system', kind: 'approval', text: question.text });
    return kept.sort((a, b) => a.at - b.at);
  }
  const pending = [...rows].reverse().find(row => row.kind === 'approval' && row.role === 'system');
  const reminder = pending ?? (question ? rows.at(-1) : undefined);
  if (!reminder) return rows;
  const kept = rows.filter(row => row.kind !== 'approval' || row.role !== 'system');
  if (pending && rows.slice(rows.indexOf(pending) + 1).some(row => row.kind === 'chat')) return kept;
  kept.push({ id: pending?.id ?? 'permission:refresh', at: reminder.at, role: 'system', kind: 'update', text: reviewAgain(lane) });
  return kept.sort((a, b) => a.at - b.at);
}

function clearedWork(messages: readonly PersonalMessage[], tasks: readonly PersonalTask[], visibleFrom: number, goals = new Set(tasks.filter(t => t.kind === 'goal').map(t => t.id))) {
  const hidden = new Set<string>();
  if (visibleFrom) {
    const old = new Set(messages.filter(m => m.at <= visibleFrom && m.role === 'human').map(m => m.eventId));
    for (const task of tasks) {
      if ((task.kind === 'goal' || (task.parent && goals.has(task.parent)))
        && ((task.fromEvent && old.has(task.fromEvent)) || (task.createdAt && task.createdAt <= visibleFrom))) hidden.add(task.id);
    }
  }
  return hidden;
}

function workProgress(task: PersonalTask, byId: Map<string, PersonalTask>, assistant?: PersonalAssistantRecord, copyTask?: string) {
  if (task.status === 'blocked') return task.lastUpdate || 'I can’t continue yet.';
  const children = task.wait?.kind === 'children' ? task.wait.taskIds.map(id => byId.get(id))
    .filter((child): child is PersonalTask => !!child && child.parent === task.id && child.fromEvent === task.fromEvent) : [task];
  if (children.some(child => child.status === 'needsYou' && child.decision?.status === 'open')) return;
  const blocked = children.find(child => child.status === 'blocked');
  if (blocked) return blocked.lastUpdate || 'I can’t continue yet.';
  const waiting = children.find(child => child.status === 'waiting' && child.wait?.kind === 'machine' &&
    child.operation?.host === child.wait.hostId && child.operation.tool.startsWith('machine.'));
  if (waiting?.operation) {
    const op = waiting.operation;
    const machine = assistant?.machines?.find(machine => machine.hostId === op.host);
    const name = machine?.name || 'computer';
    if (op.tool === 'machine.selection') return 'Select the text in TextEdit on your Mac and review it there before sharing it with me.';
    const copy = waiting.id === copyTask ? ' You can also say “use a copy” to choose a file here.' : '';
    const local = children.find(child => child.kind === 'parallelRead' && child.status === 'done' &&
      child.operation?.tool === 'host.command' && child.operation.host === assistant?.hostId);
    const receipt = local?.receipts.at(-1);
    const file = local?.operation?.argv?.at(-1);
    if (file && receipt?.phase === 'verified' && (receipt.exitCode == null || receipt.exitCode === 0))
      return `I’ve read “${file}”. I’ll finish when your ${name} connects.${copy}`;
    if (op.tool === 'machine.read' && op.argv?.[0]) return `I’ll read “${op.argv[0]}” when your ${name} connects.${copy}`;
    return `I’ll continue when your ${name} connects.${copy}`;
  }
  if (task.wait?.kind === 'timer') return 'I’ll continue at the scheduled time.';
  return task.status === 'queued' ? 'I’ll get started shortly.' : 'I’m working on it.';
}

const firstLine = (text?: string) => text?.split('\n').find(line => line.trim())?.replace(/`/g, '').trim().slice(0, 500) ?? '';

/** Summaries describe the receipt, never turn a proposed goal into a success claim. */
function verifiedOutcome(task: PersonalTask, receipt: PersonalReceipt): string {
  const operation = task.operation;
  const argv = operation?.argv ?? [];
  switch (operation?.tool) {
    case 'machine.selection': case 'machine.read': case 'machine.search': {
      const note = receipt.note?.replace(/ See Tasks for the excerpt\.$/, '');
      return note || (operation.tool === 'machine.selection'
        ? 'You shared the selected TextEdit text from your Mac.'
        : 'The paired computer returned the requested file information.');
    }
    case 'document.read': return 'I saved an excerpt from the document.';
    case 'gmail.thread': return 'I read the email conversation.';
    case 'drive.metadata': return 'I checked the Drive file details.';
    case 'room.create': return argv[2] ? `Created the chat “${argv[2]}”.` : 'Created the chat.';
    case 'room.rename': return argv[1] ? `Renamed the chat to “${argv[1]}”.` : 'Renamed the chat.';
    case 'room.addParticipant': return 'Added the participant to the chat.';
    case 'room.removeParticipant': return 'Removed the participant from the chat.';
    case 'room.send': case 'room.assign': case 'room.resume': return 'Sent the message to the chat.';
    case 'room.read': return 'I read the chat.';
    case 'room.readFile': return 'I read the file.';
  }
  // Native actions already return a short outcome before any receipt metadata.
  if (operation?.tool.startsWith('room.')) return firstLine(receipt.outputExcerpt) || 'The action finished.';
  const output = receipt.outputExcerpt.trim();
  if (output && !output.includes('\n') && output.length <= 280 && !/[`{}\[\]<>]/.test(output)) return output;
  return 'I finished that request.';
}

function cancellationProgress(task: PersonalTask, tasks: readonly PersonalTask[], answered: boolean) {
  const related = tasks.filter(t => t.id === task.id || t.parent === task.id);
  const decisions = task.kind === 'goal' ? related.filter(t => t.parent === task.id) : [task];
  if (answered && !task.receipts.length && decisions.length &&
    decisions.every(t => t.status === 'cancelled' && t.decision?.status === 'denied' && !t.receipts.length)) return;
  const cancelled = related.filter(t => t.status === 'cancelled');
  const last = cancelled.map(t => t.receipts.at(-1));
  if (cancellationPending(task, tasks)) {
    return { taskProgress: 'stopping' as const, text: 'Cancellation requested. Waiting for confirmation.' };
  }
  const uncertain = last.some(r => r?.phase === 'uncertain');
  const completed = cancelled.some(t => { const r = t.receipts.at(-1); return r?.phase === 'verified' && (r.finishedAt ?? 0) >= t.updatedAt; });
  return { taskProgress: 'resolved' as const, taskProblem: uncertain || completed, text: uncertain
    ? 'The host restarted during cancellation. Review the result before trying again.'
    : completed ? 'A step finished before it could be stopped. No further work will run.'
    : task.decision?.status === 'denied' ? 'Declined.' : 'I stopped working on that.' };
}

export function assistantConversationMessages(messages: readonly PersonalMessage[], tasks: readonly PersonalTask[], visibleFrom = 0, delegatedTasks: readonly AssistantTask[] = [], taskControls = false, assistant?: PersonalAssistantRecord, copyTask?: string): AssistantConversationMessage[] {
  const byId = new Map(tasks.filter(task => task.deletedAt == null).map(task => [task.id, task]));
  const goals = new Set(tasks.filter(t => t.kind === 'goal').map(t => t.id));
  const hidden = clearedWork(messages, tasks, visibleFrom, goals);
  const visibleEvents = new Set(messages.filter(message => message.at > visibleFrom && message.eventId).map(message => message.eventId));
  const inlineStepEvents = new Set(
    messages
      .filter(message => message.at > visibleFrom && message.role === 'assistant' && (message.kind === 'chat' || message.kind === 'delegation_failed') && message.eventId && (message.stepCount ?? 0) > 0)
      .map(message => message.eventId!)
  );
  const decisions = new Map<string, number>();
  for (const task of byId.values()) {
    const at = task.decision?.decidedAt;
    if (at == null || task.decision?.status === 'open') continue;
    const parent = task.parent && byId.get(task.parent);
    const root = parent && parent.kind === 'goal' && parent.fromEvent === task.fromEvent ? parent : task;
    decisions.set(root.id, Math.max(at, decisions.get(root.id) ?? 0));
  }
  const answered = new Set<string>();
  const executionLines = new Map<string, PersonalMessage[]>();
  for (const message of messages) {
    if (message.kind === 'asked' && message.taskId) {
      if (message.at > visibleFrom) answered.add(message.taskId);
      continue;
    }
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
    if (!answered.has(id) && !lines.some(line => line.at > visibleFrom) && !(task.fromEvent && visibleEvents.has(task.fromEvent))) continue;
    const origin: PersonalMessage = latest ?? { id: `task:${id}`, role: 'system', kind: 'update', text: '', at: task.updatedAt, taskId: id };
    if (task.status === 'needsYou' && task.decision?.status === 'open') {
      const approval = [...lines].reverse().find(line => line.kind === 'approval') ?? origin;
      const message: AssistantConversationMessage = { ...approval, kind: 'approval', text: task.decision.prompt || approval.text };
      if (latest) projected.set(approval.id, message); else added.push(message);
      continue;
    }
    const grouped = task.parent && goals.has(task.parent);
    if (taskControls || grouped || task.kind === 'goal' || (task.status === 'waiting' && task.wait?.kind === 'machine' && task.operation?.tool.startsWith('machine.'))) {
      const show = (line: PersonalMessage, progress: Pick<AssistantConversationMessage, 'text' | 'taskProgress' | 'taskProblem'>) => {
        const at = Math.max(line.at, task.updatedAt ?? 0, decisions.get(id) ?? 0);
        added.push({ ...line, role: 'system', kind: 'progress', at, ...progress });
      };
      if (grouped) continue;
      if (task.status === 'cancelled') {
        const progress = cancellationProgress(task, tasks, answered.has(id));
        if (progress) show(origin, progress);
        continue;
      }
      if (task.kind === 'goal' && (task.status === 'done' || task.status === 'failed')) {
        if (task.status === 'failed' && !messages.some(m => m.role === 'assistant' && m.taskId === id && m.kind === 'chat')) {
          show(origin, { taskProgress: 'resolved', taskProblem: true, text: task.lastUpdate || 'I couldn’t finish this request.' });
        }
        continue;
      }
      if (['queued', 'running', 'waiting', 'blocked'].includes(task.status)) {
        const text = workProgress(task, byId, assistant, copyTask);
        if (text) show(lines.find(line => line.kind === 'progress') ?? origin, {
          taskProgress: 'active', taskProblem: task.status === 'blocked', text,
        });
        continue;
      }
    }
    // Successful helpers already return their written report as an ordinary message.
    if (task.kind === 'helper' && task.status === 'done') continue;
    const receipt = task.receipts.at(-1);
    // A cost receipt records authorization consumption, before the actual provider call.
    const permissionOnly = ['model.reply', 'model.summary', 'computer.reply'].includes(task.operation?.tool ?? '');
    if (task.status === 'done' && task.decision?.status === 'approved' && (permissionOnly || task.decision.kind === 'handOff' || (!receipt && task.decision.kind === 'spend'))) continue;
    const verified = receipt?.phase === 'verified' && (receipt.exitCode === undefined || receipt.exitCode === 0);
    const problem = task.status === 'failed' || task.status === 'blocked' || receipt?.phase === 'uncertain' || (task.status === 'done' && !verified) || (task.status === 'waiting' && receipt?.phase === 'failed');
    let text: string;
    if (problem) {
      const reason = firstLine(receipt?.note) || (receipt?.phase === 'failed' || receipt?.phase === 'uncertain' ? firstLine(receipt.outputExcerpt) : '') || firstLine(task.lastUpdate);
      text = task.status === 'done' && !verified
        ? 'I couldn’t verify the outcome. Please check before trying again.'
        : reason || 'I couldn’t finish that request.';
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
    if (message.kind === 'delegation_failed' && message.role === 'assistant' && message.eventId && !message.taskId &&
      !message.legacy && !message.outside && !message.card &&
      message.text === "I didn't start anything: no project is assigned to me yet. Assign one in Tasks first.") {
      return [{ ...message, text:'I haven’t started yet. Assign me a project in my settings on your computer, then ask again.' }];
    }
    if (!message.taskId || !executionLines.get(message.taskId)?.includes(message)) return [message];
    const replacement = projected.get(message.id);
    return replacement ? [replacement] : [];
  }), ...added].sort((a, b) => a.at - b.at);
}
