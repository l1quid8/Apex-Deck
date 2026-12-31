import type { Commands, DecisionSubject } from '../generated/protocol.ts';
import type { PersonalAssistantRecord, PersonalTask } from '../personalAssistant.ts';

type BoundControl<T extends 'personal_decide_checked' | 'personal_cancel_checked'> = Omit<Commands[T], 'assistantId' | 'requestId'>;

const stale = () => new Error('This task changed or was already answered. Review the latest update.');

export function checkedDecision(record: PersonalAssistantRecord, decisionId: string, paramsHash: string, approve: boolean): BoundControl<'personal_decide_checked'> {
  const task = record.tasks.find(t => t.deletedAt == null && t.status === 'needsYou' && t.decision?.id === decisionId);
  const schedule = record.schedules?.find(s => s.status === 'proposed' && s.decision?.id === decisionId);
  const decision = task?.decision ?? schedule?.decision;
  if (!decision || decision.status !== 'open' || decision.paramsHash !== paramsHash || !Number.isSafeInteger(decision.openedAt)) throw stale();
  let subject: DecisionSubject;
  if (task && !schedule) subject = { kind: 'task', taskId: task.id };
  else if (schedule && !task) subject = { kind: 'schedule', scheduleId: schedule.id, everyMs: schedule.everyMs, dailyAt: schedule.dailyAt, timezone: record.timezone };
  else throw stale();
  return { expectedHostId: record.hostId, subject, decisionId, paramsHash, expectedOpenedAt: decision.openedAt, approve };
}

export function checkedCancellation(record: PersonalAssistantRecord, taskId: string): BoundControl<'personal_cancel_checked'> {
  const task = record.tasks.find(t => t.deletedAt == null && t.id === taskId);
  if (!task?.fromEvent || !Number.isSafeInteger(task.updatedAt) || ['done', 'failed', 'cancelled'].includes(task.status)) throw stale();
  return { expectedHostId: record.hostId, taskId, expectedFromEvent: task.fromEvent, expectedUpdatedAt: task.updatedAt };
}

export function cancellationPending(task: PersonalTask, tasks: readonly PersonalTask[]): boolean {
  if (task.status !== 'cancelled') return false;
  const pending = (t: PersonalTask) => {
    const receipt = t.receipts?.at(-1);
    return receipt?.phase === 'attempted' && receipt.finishedAt == null;
  };
  return pending(task) || (task.kind === 'goal' && tasks.some(t => t.parent === task.id && pending(t)));
}

export function operationArguments(argv: string[]): string {
  return argv.map(arg => /^[\w./-]+$/.test(arg) ? arg : JSON.stringify(arg)).join(' ');
}
