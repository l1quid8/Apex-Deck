import type { AssistantRef, ProjectRef } from './assistantIdentity.ts';
import type { Pane, ParticipantConfig, RoomOptions } from './types.ts';

export type AssistantTaskStatus = 'proposed' | 'needs_clarification' | 'queued' | 'running' | 'needs_you' | 'ready_for_review' | 'applying' | 'done' | 'failed' | 'cancelled' | 'interrupted';
export interface AssistantTaskOwner {
  workspaceId: string;
  cwd: string;
  hostId: string;
  conversationId: string;
}
export interface AssistantExecutionPane extends Pane {
  kind: 'chat';
  participants: ParticipantConfig[];
  options: RoomOptions;
  started: true;
  assistantTaskId: string;
  hostId: string;
  executionPath: string;
}
export interface AssistantTaskDestination {
  threadId: string | null;
  workers: string[];
  newThread: boolean;
  newThreadTitle?: string | null;
}
export type AssistantTaskMode = 'read_only' | 'in_place' | 'isolated';
export interface TaskHistoryEntry { atMs: number; kind: string; text: string }
export interface AssistantLineage { assistant: AssistantRef; project: ProjectRef; sourceEventId: string; delegationId: string }
export interface AssistantTask {
  lineage?: AssistantLineage;
  workerNames?: Record<string, string>;
  conversationProgress?: import('./assistantHandoffModel').TaskConversationProgress;
  conversationEvents?: import('./assistantHandoffModel').TaskConversationEvent[];
  availableHandoffActions?: ('stop' | 'retry' | 'open')[];
  desiredState?: 'running' | 'paused' | 'cancelled';
  pauseReason?: 'assistant' | 'manual' | null;
  controlRevision?: number;
  id: string;
  workspaceId: string;
  owner: AssistantTaskOwner;
  destination: AssistantTaskDestination | null;
  origin: 'human_request' | 'proposal';
  originalRequest: string;
  brief: string;
  evidence: string[];
  reviewCriteria: string[];
  parentThreadId: string | null;
  executionThreadId: string | null;
  workers: string[];
  attempts: { number: number; runId: string; status: AssistantTaskStatus; startedAtMs: number; finishedAtMs: number | null; reviewRevision: number | null; usage: TaskUsage | null }[];
  status: AssistantTaskStatus;
  /** Present when this record was imported from an older copy. Never presented as verified. */
  legacy?: import('./legacyImport').LegacyMarker | null;
  result: string | null;
  resultData?: { deletedAtMs?: number; reopenable?: boolean; reopenBlocked?: boolean; startProblem?: { atMs: number; reason: string }; reviewDiff?: string; checks?: unknown[]; checkResults?: unknown[]; exclusions?: string[]; executionPath?: string; baselineCommit?: string; resultCommit?: string; pendingApprovals?: unknown[]; pendingQuestions?: unknown[]; startup?: unknown; startupPreflight?: unknown; integrationPlan?: unknown; applyJournal?: string; archivedAtMs?: number; dismissedAtMs?: number; worktreeDiskBytes?: number; spendLimitMicros?: number | null; budgetPaused?: boolean; taskHistory?: TaskHistoryEntry[] } | null;
  revision: number;
  mode: AssistantTaskMode;
  usage: TaskUsage | null;
  createdAtMs: number;
  updatedAtMs: number;
}
export interface TaskUsage { inputTokens?: number | null; outputTokens?: number | null; costMicros?: number | null }
export interface AssistantTaskSnapshot { project?: ProjectRef; workspaceId: string; revision: number; tasks: AssistantTask[]; routingThreads?: { id: string; title?: string | null; workers: ParticipantConfig[] }[]; namedOnlyWorkerIds?: string[]; executions: { taskId: string; workspaceId: string; threadId: string; mode: AssistantTaskMode; tombstonedAtMs: number | null; pane?: AssistantExecutionPane }[] }
export interface PendingAssistantRequest {
  lineage?: AssistantLineage;
  requestId: string;
  text: string;
  owner: AssistantTaskOwner;
  destination: AssistantTaskDestination | null;
  newWorkerProfiles: ParticipantConfig[];
  mode: AssistantTaskMode;
  checks: string[][];
  threadLabels?: { id: string; label: string }[];
  workerProfiles?: ParticipantConfig[];
  spendLimitMicros?: number | null;
}

export function pendingRequestStorageKey(owner: AssistantTaskOwner, assistant?: AssistantRef): string {
  const suffix = assistant ? `:${encodeURIComponent(JSON.stringify([assistant.hostId, assistant.assistantId]))}` : '';
  return `apex-agent-pending:${encodeURIComponent(owner.workspaceId)}:${encodeURIComponent(owner.cwd)}:${encodeURIComponent(owner.hostId)}:${encodeURIComponent(owner.conversationId)}${suffix}`;
}

export function pendingRequestMatchesOwner(pending: PendingAssistantRequest, owner: AssistantTaskOwner, assistant?: AssistantRef): boolean {
  return isTaskOwnedBy({ owner: pending.owner }, owner) && (assistant ? taskBelongsToAssistant(pending, assistant) : !pending.lineage);
}

export function loadPendingRequest(storage: Pick<Storage, 'getItem' | 'removeItem'>, owner: AssistantTaskOwner, assistant?: AssistantRef): PendingAssistantRequest | null {
  const key = pendingRequestStorageKey(owner, assistant);
  const raw = storage.getItem(key);
  if (!raw) return null;
  try {
    const pending = JSON.parse(raw) as PendingAssistantRequest;
    if (typeof pending.requestId === 'string' && typeof pending.text === 'string' && pendingRequestMatchesOwner(pending, owner, assistant)) return { ...pending, checks: Array.isArray(pending.checks) ? pending.checks : [], mode: pending.mode === 'isolated' || pending.mode === 'read_only' ? pending.mode : 'in_place' };
  } catch { /* discard malformed local recovery state */ }
  storage.removeItem(key);
  return null;
}

export function savePendingRequest(storage: Pick<Storage, 'setItem'>, pending: PendingAssistantRequest, owner: AssistantTaskOwner, assistant?: AssistantRef): void {
  if (!pendingRequestMatchesOwner(pending, owner, assistant)) throw new Error('A pending request cannot be reused for a different assignment.');
  storage.setItem(pendingRequestStorageKey(owner, assistant), JSON.stringify(pending));
}

export function clearPendingRequest(storage: Pick<Storage, 'removeItem'>, owner: AssistantTaskOwner, assistant?: AssistantRef): void {
  storage.removeItem(pendingRequestStorageKey(owner, assistant));
}

export function assistantMessageArgs(owner: AssistantTaskOwner, pending: PendingAssistantRequest, threadLabels: { id: string; label: string }[], checks?: string[][]) {
  if (!pendingRequestMatchesOwner(pending, owner)) throw new Error('A pending request cannot be sent for a different assignment.');
  return {
    workspaceId: owner.workspaceId, cwd: owner.cwd, hostId: owner.hostId, conversationId: owner.conversationId,
    requestId: pending.requestId, text: pending.text, destination: pending.destination,
    newWorkerProfiles: pending.newWorkerProfiles, threadLabels: pending.threadLabels ?? threadLabels, mode: pending.mode,
    checks: checks ?? pending.checks,
    workerProfiles: pending.workerProfiles ?? [],
    spendLimitMicros: pending.spendLimitMicros ?? null,
  };
}

export function assistantTaskActionArgs(task: AssistantTask, action: string, payload: { text?: string; destination?: AssistantTaskDestination; newWorkerProfiles?: ParticipantConfig[]; checks?: string[][]; mode?: AssistantTaskMode; spendLimitMicros?: number | null } = {}) {
  return { taskId: task.id, revision: task.revision, owner: task.owner, mode: task.mode, action, ...payload };
}

export function assistantProfileChoices(profiles: ParticipantConfig[]): ParticipantConfig[] {
  return profiles.filter((profile) => !profile.media && (profile.backend.kind === 'open_ai_compatible'
    || (profile.backend.kind === 'agent' && profile.backend.tool === 'claude_code')));
}

/** A new task worker is an ordinary text participant, separate from the restricted assistant profile. */
export function taskWorkerChoices(profiles: ParticipantConfig[]): ParticipantConfig[] {
  return profiles.filter((profile) => !profile.media);
}

export function isTaskOwnedBy(task: Pick<AssistantTask, 'owner'>, owner: AssistantTaskOwner): boolean {
  return task.owner.workspaceId === owner.workspaceId && task.owner.cwd === owner.cwd
    && task.owner.hostId === owner.hostId && task.owner.conversationId === owner.conversationId;
}

export function taskStatusLabel(status: AssistantTaskStatus | string): string {
  const labels: Record<string, string> = {
    proposed: 'Proposed', needs_clarification: 'Needs clarification', queued: 'Queued', running: 'Running',
    needs_you: 'Waiting for you', ready_for_review: 'Ready for review', applying: 'Applying', done: 'Done',
    failed: 'Failed', cancelled: 'Cancelled', interrupted: 'Interrupted',
  };
  return labels[status] ?? status.replaceAll('_', ' ');
}

export function taskUsageLabel(usage?: TaskUsage | null): string {
  if (!usage) return 'Usage: Unknown';
  const count = (value?: number | null) => value == null ? 'Unknown' : String(value);
  const cost = usage.costMicros == null ? 'Unknown' : `$${(usage.costMicros / 1_000_000).toFixed(4)}`;
  return `Usage: ${count(usage.inputTokens)} in · ${count(usage.outputTokens)} out · cost ${cost}`;
}

/** Keep the request ID and its original scope when a reply may have been lost. */
export function retainRequestForRetry<T extends PendingAssistantRequest>(pending: T): T { return pending; }

export function taskThreadLinks(task: Pick<AssistantTask, 'parentThreadId' | 'executionThreadId'>): { id: string; label: string }[] {
  const links = task.parentThreadId ? [{ id: task.parentThreadId, label: 'Parent thread' }] : [];
  if (task.executionThreadId && task.executionThreadId !== task.parentThreadId) links.push({ id: task.executionThreadId, label: 'Linked worker chat' });
  return links;
}

/** Reject a snapshot from a different project/host/folder, but hide tasks left by an older monitor assignment. */
export function assistantTasksForOwner(snapshot: AssistantTaskSnapshot, owner: AssistantTaskOwner): AssistantTask[] {
  if (snapshot.workspaceId !== owner.workspaceId) throw new Error('The assistant received tasks for a different project.');
  for (const task of snapshot.tasks) {
    if (task.workspaceId !== owner.workspaceId || task.owner.workspaceId !== owner.workspaceId
      || task.owner.cwd !== owner.cwd || task.owner.hostId !== owner.hostId) {
      throw new Error('The assistant received a task for a different project folder or machine.');
    }
  }
  return snapshot.tasks.filter((task) => task.owner.conversationId === owner.conversationId);
}

export function isSnapshotForOwner(snapshot: AssistantTaskSnapshot, owner: AssistantTaskOwner): boolean {
  try { assistantTasksForOwner(snapshot, owner); return true; } catch { return false; }
}

/** An archived task can't run again, so a failed or interrupted one is finished too. */
export function isArchivedTask(task: Pick<AssistantTask, 'resultData'>): boolean {
  return typeof task.resultData?.archivedAtMs === 'number';
}

export function archivedTaskIds(snapshot: AssistantTaskSnapshot): Set<string> {
  return new Set([
    ...snapshot.executions.filter((entry) => entry.tombstonedAtMs != null).map((entry) => entry.taskId),
    ...snapshot.tasks.filter(isArchivedTask).map((task) => task.id),
  ]);
}

export function canReconcileTask(task: Pick<AssistantTask, 'status' | 'mode' | 'resultData'>): boolean {
  return task.mode === 'isolated' && (task.status === 'applying' || task.status === 'interrupted')
    && task.resultData?.integrationPlan != null && typeof task.resultData.applyJournal === 'string'
    && task.resultData.applyJournal.length > 0;
}

export function isTerminalTask(status: AssistantTaskStatus | string): boolean {
  return status === 'done' || status === 'failed' || status === 'cancelled' || status === 'interrupted';
}

/** Why a task's worker chat can't be deleted or moved to Trash yet, or null when it can. The machine
 * cancels an unfinished task to delete its chat, so work that could still continue is finished in Tasks first. */
export function taskChatRemovalBlock(task: Pick<AssistantTask, 'status' | 'resultData'> | undefined): string | null {
  if (!task) return "Still loading this task's status.";
  if (task.status === 'done' || task.status === 'cancelled') return null;
  if (!isTerminalTask(task.status)) return 'This task is still going. Stop it in Tasks first.';
  if (isArchivedTask(task)) return null;
  return typeof task.resultData?.deletedAtMs === 'number' ? 'Restore this deleted task in Tasks first.' : 'This task can still continue. Finish or cancel it in Tasks first.';
}

/** How many attempts a stopped or finished job had, when a message in its thread would start it again.
 * Its machine says so (`reopenable`): one that can't do it, or that no longer has the thread, doesn't. */
export function reopenAfterAttempts(task: Pick<AssistantTask, 'status' | 'resultData'> & Partial<Pick<AssistantTask, 'attempts'>> | undefined): number | null {
  if (task?.resultData?.reopenable !== true || (task.status !== 'cancelled' && task.status !== 'done')) return null;
  return task.attempts?.length || null;
}

/** A job that ran and was stopped. Retry starts it again in the same worker thread. */
export function canReopenTask(task: Pick<AssistantTask, 'status' | 'resultData'> & Partial<Pick<AssistantTask, 'attempts'>>): boolean {
  return task.status === 'cancelled' && reopenAfterAttempts(task) !== null;
}

/** Why a stopped or finished job doesn't offer to reopen: nothing on a job that is over can raise its limit. */
export function reopenBlockedReason(task: Pick<AssistantTask, 'resultData'>): string | null {
  return task.resultData?.reopenBlocked === true
    ? "This job reached its spend limit, or its cost wasn't reported, so it can't be reopened. Ask for the rest as a new job." : null;
}

/** What writing in a job's own thread does right now, for its empty message box. Null leaves the usual words. */
export function taskThreadHint(task: Parameters<typeof reopenAfterAttempts>[0]): string | null {
  if (!task || typeof task.resultData?.deletedAtMs === 'number') return null;
  if (isArchivedTask(task)) return "This job is archived, so it can't run again.";
  if (reopenBlockedReason(task)) return "This job can't be reopened: it reached its spend limit, or its cost wasn't reported.";
  if (reopenAfterAttempts(task) === null) return null;
  return `This job is ${task.status === 'done' ? 'finished' : 'stopped'}. Send a message to reopen it.`;
}

export function shouldSuggestArchive(task: Pick<AssistantTask, 'mode' | 'status' | 'updatedAtMs' | 'resultData'>, nowMs = Date.now()): boolean {
  return task.mode === 'isolated' && isTerminalTask(task.status) && !isArchivedTask(task)
    && nowMs - task.updatedAtMs >= 14 * 24 * 60 * 60 * 1000;
}

/** A tool-free planner proposes scope; only an explicit task approval starts work. */
export interface HandoffPreparation {
  requestId: string;
  batchId: string;
  owner: AssistantTaskOwner;
  revision: number;
  originalRequest: string;
  brief: string;
  destination: AssistantTaskDestination;
  mode: 'isolated' | 'read_only';
  reviewCriteria: string[];
}
export interface HandoffChild {
  payload: HandoffPreparation;
  project: string;
  status: 'pending' | 'proposed' | 'offline' | 'uncertain' | 'failed';
  taskId?: string;
  error?: string;
}
export interface HandoffBatch {
  id: string;
  originalRequest: string;
  createdAt: number;
  children: HandoffChild[];
}
export function handoffPreparationArgs(child: HandoffChild, owner: AssistantTaskOwner): HandoffPreparation {
  if (!isTaskOwnedBy({ owner: child.payload.owner }, owner)) throw new Error('The handoff assignment changed. Reconfirm the affected work.');
  return child.payload;
}

/** Exact recorded origin; the selected view never supplies task ownership. */
export function taskBelongsToAssistant(task: { lineage?: AssistantLineage | null }, assistant: AssistantRef): boolean {
  return task.lineage?.assistant.hostId === assistant.hostId && task.lineage.assistant.assistantId === assistant.assistantId;
}
export function taskControlLabel(task: { status: AssistantTaskStatus; desiredState?: AssistantTask['desiredState']; attempts?: { finishedAtMs: number | null }[] }): string {
  if (task.status === 'interrupted') return 'Interrupted';
  if (task.desiredState === 'paused') return task.status === 'running' || (task.status === 'needs_you' && task.attempts?.at(-1)?.finishedAtMs == null) ? 'Pausing' : 'Paused';
  return taskStatusLabel(task.status);
}

export const taskDisplayStatus = taskControlLabel;
