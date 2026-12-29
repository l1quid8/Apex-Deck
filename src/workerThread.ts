import type { WorkerRoom } from './chatCatalog.ts';
import type { ParticipantConfig } from './types.ts';
import type { AssistantRef } from './assistantIdentity.ts';
import type { DelegatedWorkLink } from './personalAssistant.ts';
import { isTerminalTask, taskBelongsToAssistant, type AssistantTask } from './assistantTaskModel.ts';

export const WORKER_THREADS = 'alfred_worker_threads_v1';

export function matchesAlfredThread(
  id: string, room: WorkerRoom | null | undefined, assistant: AssistantRef, tasks: readonly AssistantTask[], links: readonly DelegatedWorkLink[] = [],
): boolean {
  const projected = links.filter(link => link.executionThreadId === id);
  if (projected.length && (projected.length !== 1 || projected[0].deleted || projected[0].taskId !== room?.assistantTaskId)) return false;
  const matches = tasks.filter(task => task.executionThreadId === id);
  if (!matches.length) return true;
  const [task] = matches;
  return matches.length === 1 && task.id === room?.assistantTaskId && taskBelongsToAssistant(task, assistant)
    && task.lineage?.project.hostId === assistant.hostId && task.resultData?.deletedAtMs == null;
}

export function workerControlBlock(online: boolean, supported: boolean, full: boolean): string | undefined {
  if (!online) return 'Reconnect to the project machine first.';
  if (!supported) return 'Update Apex Deck on the project machine to manage this thread.';
  if (!full) return 'Full access to the project machine is required.';
}

function settledReadOnlyReview(room: WorkerRoom): boolean {
  return !!room.assistantTaskId && room.assistantTaskMode === 'read_only' && room.assistantTaskStatus === 'ready_for_review'
    && room.assistantTaskSettledReadOnlyReview === true && !room.assistantTaskHidden && !room.assistantTaskLinked;
}

export function workerTrashBlock(room: WorkerRoom, busy = false): string | undefined {
  if (busy || room.assistantTaskStatus === 'running') return 'Stop the work and wait for the agents to finish first.';
  if (settledReadOnlyReview(room)) return;
  if (room.assistantTaskStatus === 'ready_for_review') return 'Review this work before moving the thread to Trash.';
  if (!room.assistantTaskStatus || !isTerminalTask(room.assistantTaskStatus)) return 'Wait for the work to finish first.';
}

export function originalAgent(room: WorkerRoom, id: string): boolean {
  return !!room.assistantTaskId && room.assistantTaskWorkers?.includes(id) === true;
}

export function confirmOriginalRemoval(name: string): boolean {
  return window.confirm(`Remove ${name} from this thread? Messages stay here. You can’t add ${name} back to this thread.`);
}

export function workerMemberBlock(room: WorkerRoom, member?: string, busy = false): string | undefined {
  if (!room.assistantTaskId) return;
  if (room.assistantTaskStatus === 'applying') return 'Wait for the project changes to finish.';
  if (room.assistantTaskLinked) return 'This linked project allows only the agreed agent.';
  if (!member || !originalAgent(room, member)) return;
  if (busy || (room.assistantTaskStatus !== 'done' && room.assistantTaskStatus !== 'cancelled' && !settledReadOnlyReview(room))) {
    return 'Wait for work to finish before removing an original agent.';
  }
  if (room.assistantTaskCanRemoveOriginal !== true || room.assistantTaskHidden) return 'This thread requires the original agent.';
}

export function teammateBlock(room: WorkerRoom, profile: ParticipantConfig): string | undefined {
  if (!room.assistantTaskId) return;
  if (originalAgent(room, profile.id)) return 'You can’t add an original agent back to this thread.';
  if (profile.media || (room.assistantTaskMode === 'read_only' && profile.backend.kind === 'cli')) return 'Choose a text agent with built-in access controls.';
  if (room.assistantTaskMode === 'isolated' && profile.backend.kind !== 'scripted'
    && !(profile.backend.kind === 'agent' && profile.backend.tool === 'claude_code')) return 'This isolated copy requires a Claude Code agent.';
}

export function teammate(room: WorkerRoom, profile: ParticipantConfig): ParticipantConfig {
  return room.assistantTaskMode === 'read_only' ? { ...profile, access: 'read' } : profile;
}

export function teammateHint(room: WorkerRoom): string {
  const scope = room.assistantTaskMode === 'isolated' ? 'Only Claude Code agents can join this isolated copy. '
    : room.assistantTaskMode === 'read_only' ? 'New agents join with read-only access. ' : '';
  return scope + 'Mention a new agent by name to ask it to reply.';
}
