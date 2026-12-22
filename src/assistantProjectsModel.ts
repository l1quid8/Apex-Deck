import { projectIdentityKey, type AssistantRef, type ProjectRef } from './assistantIdentity.ts';
import { assistantTasksForOwner, isArchivedTask, isTerminalTask, taskBelongsToAssistant, taskDisplayStatus, type AssistantTask, type AssistantTaskOwner, type AssistantTaskSnapshot } from './assistantTaskModel.ts';
import type { ParticipantConfig } from './types.ts';
import type { PersonalAssistantRecord } from './personalAssistant.ts';

export function projectTasks(snapshot: AssistantTaskSnapshot, owner: AssistantTaskOwner, project: ProjectRef, assistant: AssistantRef): AssistantTask[] {
  if (snapshot.project && projectIdentityKey(snapshot.project) !== projectIdentityKey(project)) throw new Error('The host returned a different project.');
  if (project.hostId !== assistant.hostId || project.workspaceId !== owner.workspaceId) throw new Error('This project is not on the assistant’s machine.');
  return assistantTasksForOwner(snapshot, owner).filter(task => taskBelongsToAssistant(task, assistant) && !!task.lineage && projectIdentityKey(task.lineage.project) === projectIdentityKey(project));
}
export function assignmentBlocked(record: PersonalAssistantRecord, project: ProjectRef): string | undefined {
  if (project.hostId !== record.hostId) return 'Assignments can be added only on this assistant’s machine.';
  const path = project.cwd.replace(/\/$/, '');
  if (!record.allowedFolders.some(folder => { const root = folder.replace(/\/$/, ''); return path === root || path.startsWith(`${root}/`); })) return 'This folder is outside the assistant’s existing folder grants. Allow this folder before assigning it.';
}
/** Match the host assignment guard: failed work still requires cancellation until
 * it is archived, and any retained checkout lease keeps even a terminal task assigned. */
export function activeProjectTask(task: Pick<AssistantTask,'status'|'resultData'>): boolean {
  const finished = ['done','cancelled'].includes(task.status) || (isTerminalTask(task.status) && isArchivedTask(task));
  return !finished || (task.resultData as {leaseHeld?:unknown}|null|undefined)?.leaseHeld === true;
}

/** Saved worker IDs alone do not prove that the model, access or prompt still matches the roster. */
export function sameWorkerConfiguration(left: ParticipantConfig, right: ParticipantConfig): boolean {
  const canonical = (value: unknown): unknown => Array.isArray(value) ? value.map(canonical) : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).filter(([,item])=>item!==undefined).sort(([a],[b])=>a.localeCompare(b)).map(([key,item])=>[key,canonical(item)])) : value;
  return JSON.stringify(canonical(left)) === JSON.stringify(canonical(right));
}

export const taskAccessLabel = (mode: AssistantTask['mode']) => mode === 'read_only' ? 'Read only' : mode === 'isolated' ? 'Separate copy' : 'Edit project folder';

const elapsed = (ms: number) => {
  const minutes = Math.max(0, Math.floor(ms / 60000));
  if (minutes < 1) return 'just started';
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
};

/** The state and detail a project card shows for one active job. */
export function projectJobState(task: Pick<AssistantTask,'status'|'desiredState'|'attempts'>, nowMs = Date.now()): { state: string; detail: string } {
  if (task.status === 'proposed') return { state: 'Waiting for approval', detail: 'Not started' };
  const label = taskDisplayStatus(task);
  if (task.status !== 'running' || task.desiredState === 'paused') return { state: label, detail: '' };
  const started = task.attempts.at(-1)?.startedAtMs;
  return { state: started ? `${label} · ${elapsed(nowMs - started)}` : label, detail: 'Watchdog on' };
}
