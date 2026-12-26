import type { AssistantTask, AssistantTaskSnapshot } from './assistantTaskModel.ts';
import { assistantTasksForOwner } from './assistantTaskModel.ts';
import type { Backend } from './backend.ts';
import type { ReplyOffer } from './replyDecision.ts';
import type { RoomState } from './types.ts';

/** The only source of a delegated reply card is the worker's own live offer. */
export function delegatedReplyOffer(offer: ReplyOffer | null): ReplyOffer | null {
  const card = offer?.decision;
  if (!card || !offer) return null;
  if (card.kind === 'question') return card.to && card.prompt ? offer : null;
  return ['pull_request', 'merge', 'fix_checks', 'fix_failed', 'merging'].includes(card.kind) && offer.checkout && card.head ? offer : null;
}

type Approval = RoomState['approvals'][number];
type Question = NonNullable<RoomState['questions']>[number];
export type DelegatedWait = { kind: 'approval'; entry: Approval } | { kind: 'question'; entry: Question };

/** Paused workers keep their existing resume/stop confirmation, never an inline bypass. */
export function delegatedWaitRun(task: AssistantTask): string | null {
  const attempt = task.attempts?.at(-1);
  return task.lineage && task.executionThreadId && task.status === 'needs_you' && task.desiredState !== 'paused' && task.desiredState !== 'cancelled'
    && task.resultData?.archivedAtMs == null && task.resultData?.deletedAtMs == null && task.resultData?.dismissedAtMs == null
    && attempt && attempt.finishedAtMs == null && (task.resultData?.pendingApprovals?.length || task.resultData?.pendingQuestions?.length)
    ? attempt.runId : null;
}

/** Match both the durable task and the current execution, not a similarly named room. */
export function liveDelegatedWaits(task: AssistantTask, state: RoomState): DelegatedWait[] {
  const run = delegatedWaitRun(task), owner = task.lineage?.assistant;
  if (!run || !owner || state.assistantTaskId !== task.id || state.runId !== run || state.assistantOwner?.hostId !== owner.hostId || state.assistantOwner.assistantId !== owner.assistantId) return [];
  const has = (entries: unknown[] | undefined, request: string) => entries?.some(item => !!item && typeof item === 'object' && (item as {request?: unknown}).request === request);
  return [
    ...(state.approvals ?? []).filter(entry => has(task.resultData?.pendingApprovals, entry.request)).map(entry => ({kind: 'approval' as const, entry})),
    ...(state.questions ?? []).filter(entry => has(task.resultData?.pendingQuestions, entry.request)).map(entry => ({kind: 'question' as const, entry})),
  ];
}

/** Resolve the exact task again before any worker-card mutation. */
export async function freshDelegatedTask(backend: Backend, task: AssistantTask): Promise<AssistantTask> {
  if (!task.lineage || !task.executionThreadId) throw new Error('This worker task has no verified owner.');
  const snapshot = await backend.call<AssistantTaskSnapshot>('assistant_tasks_list', {owner: task.owner, includeDiffs: false});
  const latest = assistantTasksForOwner(snapshot, task.owner).find(item => item.id === task.id);
  const owner = task.lineage.assistant;
  if (!latest || latest.revision !== task.revision || latest.executionThreadId !== task.executionThreadId
      || latest.desiredState === 'cancelled' || latest.status === 'cancelled' || latest.resultData?.deletedAtMs != null || latest.resultData?.archivedAtMs != null || latest.resultData?.dismissedAtMs != null
      || latest.lineage?.assistant.hostId !== owner.hostId || latest.lineage.assistant.assistantId !== owner.assistantId
      || latest.lineage.project.hostId !== task.lineage.project.hostId || latest.lineage.project.workspaceId !== task.lineage.project.workspaceId
      || latest.lineage.project.cwd !== task.lineage.project.cwd) throw new Error('This task changed. Review the updated request.');
  return latest;
}

/** Only the three original reply-card actions receive this additional task-owner check. */
export function guardDelegatedReplyBackend(backend: Backend, task: AssistantTask): Backend {
  const call: Backend['call'] = async <T>(...request: Parameters<Backend['call']>): Promise<T> => {
    const [command,args] = request;
    if (['room_thread_git_action','room_post_to','room_reply_decision_dismiss'].includes(command)) {
      if ((args as {id?: string})?.id !== task.executionThreadId) throw new Error('This card belongs to a different worker thread.');
      await freshDelegatedTask(backend, task);
    }
    return backend.call<T>(...request);
  };
  return new Proxy(backend,{get(target,key){return key === 'call' ? call : Reflect.get(target,key,target);}});
}

/** Before answering, re-read the exact owner, task revision, execution run, and live request. */
export async function answerDelegatedWait(backend: Backend, task: AssistantTask, shown: DelegatedWait, answer: boolean | string[][] | null): Promise<void> {
  const run = delegatedWaitRun(task), room = task.executionThreadId;
  if (!run || !room || !backend.roomState) throw new Error('Open the worker thread to review this request.');
  const latest = await freshDelegatedTask(backend,task);
  if (delegatedWaitRun(latest) !== run) throw new Error('This task changed. Review the updated request.');
  const state = await backend.roomState(room);
  const fresh = liveDelegatedWaits(latest, state).find(wait => wait.kind === shown.kind && wait.entry.request === shown.entry.request);
  if (!fresh || JSON.stringify(fresh.entry) !== JSON.stringify(shown.entry)) throw new Error('This request changed or was already answered.');
  if (shown.kind === 'approval' && typeof answer === 'boolean') {
    if (shown.entry.action.expires_at != null && shown.entry.action.expires_at <= Date.now()) throw new Error('This approval expired.');
    // Parent handoffs grant only the exact action once; standing grants remain in the original thread.
    await backend.roomDecide(room, shown.entry.request, answer, false);
  } else if (shown.kind === 'question' && (answer === null || Array.isArray(answer))) {
    await backend.roomAnswer(room, shown.entry.request, answer);
  } else throw new Error('The answer does not match this request.');
}

/** The older mention-based ship card is a fallback, not a second approval for the same worker. */
export function delegatedShipKey(hostId: string, assistantId: string, room: string, repo: string, pr: number): string {
  return JSON.stringify([hostId, assistantId, room, repo, pr]);
}
