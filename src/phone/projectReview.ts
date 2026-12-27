import { assistantTasksForOwner, isArchivedTask, type AssistantTaskOwner, type AssistantTaskSnapshot } from '../assistantTaskModel.ts';
import type { AssistantRef } from '../assistantIdentity.ts';
import type { AssistantRegistryState } from '../assistantRegistry.ts';
import type { ProjectMonitor } from '../apexAgentModel.ts';
import type { LinkedJob, SharedProject } from '../alfred/projectLinks.ts';
import type { PhoneHost } from '../phoneBackend.ts';
import { isPaired } from '../phoneRules.ts';
import type { WorkspaceTaskRow } from '../workspaceTasks.ts';

export type ProjectReviewInput = {
  assistant: AssistantRef;
  grant: SharedProject;
  job: LinkedJob;
  hosts(): readonly PhoneHost[];
  rows: readonly WorkspaceTaskRow[];
  registry: AssistantRegistryState;
};

const stale = 'This review is out of date. Refresh the project on its computer.';
const present = (value: unknown): value is string => typeof value === 'string' && !!value.trim();
const sameOwner = (a: AssistantTaskOwner, b: AssistantTaskOwner) => a.workspaceId === b.workspaceId &&
  a.hostId === b.hostId && a.conversationId === b.conversationId && a.cwd === b.cwd;

function pairedHost({ hosts, grant, assistant }: ProjectReviewInput) {
  const matches = hosts().filter(host => {
    const status = host.connection.get().status;
    return isPaired(host.machine) && status.kind === 'connected' && status.hostId === grant.computerId;
  });
  if (matches.length === 1 && matches[0].tier === 'full' && grant.computerId !== assistant.hostId &&
      matches[0].supports('assistant_delegation')) return matches[0];
}

function reviewedTask({ grant, job, assistant }: ProjectReviewInput, owner: AssistantTaskOwner, snapshot: AssistantTaskSnapshot) {
  const run = job.snapshot;
  const project = snapshot.project;
  if (!project || project.hostId !== grant.computerId || project.workspaceId !== owner.workspaceId || project.cwd !== owner.cwd) return;
  const tasks = assistantTasksForOwner(snapshot, owner).filter(task => task.id === run.taskId);
  const task = tasks[0];
  if (tasks.length !== 1 || task.legacy || isArchivedTask(task) || task.resultData?.deletedAtMs != null ||
      task.revision !== run.taskRevision || task.status !== 'ready_for_review' || task.executionThreadId !== run.threadId ||
      task.desiredState === 'cancelled' || task.desiredState === 'paused' ||
      task.mode !== (job.mode === 'isolated' ? 'isolated' : 'read_only')) return;
  const latest = task.attempts.at(-1);
  if (!latest || latest.runId !== run.runId || latest.status !== 'ready_for_review' || latest.reviewRevision !== task.revision) return;
  const executions = snapshot.executions.filter(entry => entry.taskId === task.id);
  if (executions.length !== 1 || executions[0].threadId !== run.threadId || executions[0].mode !== task.mode ||
      executions[0].workspaceId !== owner.workspaceId || executions[0].tombstonedAtMs != null) return;
  const data = task.resultData;
  const context = data && 'delegationContext' in data ? data.delegationContext : undefined;
  const requests = Array.isArray(context) ? context.filter(item => item?.source === 'projectRequest') : [];
  const request = requests[0];
  if (requests.length === 1 && request.hostId === assistant.hostId && request.assistantId === assistant.assistantId &&
      request.messageId === job.messageId && request.jobId === job.id && present(request.eventId) &&
      job.id === 'job:' + grant.id + ':' + request.eventId) return task;
}

export function projectReviewTarget(input: ProjectReviewInput) {
  const { grant, job, rows, registry } = input;
  const run = job.snapshot;
  if (!present(grant.computerId) || !present(grant.id) || !present(job.messageId) || grant.id !== job.grantId || job.pending || run.state !== 'review' ||
      !present(run.taskId) || !present(run.runId) || !present(run.threadId) || !Number.isSafeInteger(run.taskRevision) ||
      (job.mode === 'isolated' ? !grant.isolated : job.mode !== 'readOnly')) return stale;
  const host = pairedHost(input);
  if (!host) return 'Summary only. Pair this phone directly with the project computer and reconnect with full access.';
  const matches = rows.filter(row => row.source === 'project' && row.taskId === run.taskId && row.verifiedHostId === grant.computerId);
  if (!matches.length) return 'Summary only. Open the linked project on this phone to load the task.';
  const row = matches[0], owner = row.owner;
  if (matches.length !== 1 || !owner || row.offline || row.projectName !== grant.project || row.routeHostId !== host.machine.id ||
      owner.hostId !== host.machine.id || !present(owner.conversationId) || !present(owner.workspaceId) || !present(owner.cwd) ||
      row.project?.hostId !== grant.computerId || row.project.cwd !== owner.cwd || row.project.workspaceId !== owner.workspaceId ||
      row.revision !== run.taskRevision || row.status !== 'ready_for_review') return stale;
  const entries = Object.values(registry.owners).filter(entry => sameOwner(entry.owner, owner) && entry.authenticatedHostId === grant.computerId);
  const snapshot = entries[0]?.snapshot;
  try {
    if (entries.length !== 1 || !snapshot || !reviewedTask(input, owner, snapshot)) return stale;
  } catch { return stale; }
  const key = JSON.stringify([input.assistant, grant.computerId, grant.id, job.id, job.revision, owner, run.taskId, run.runId, run.threadId, run.taskRevision]);
  return { input, host, owner, key };
}

export type ReviewTarget = Exclude<ReturnType<typeof projectReviewTarget>, string>;
export type ReviewData = { diff?: string; checks: unknown };

export async function readProjectReview({ host, input, owner }: ReviewTarget, current: () => boolean): Promise<ReviewData> {
  const need = () => {
    if (!current() || pairedHost(input) !== host) throw new Error(stale);
  };
  const checkAssignment = async () => {
    const monitor = await host.backend.call<ProjectMonitor | null>('monitor_get', { workspaceId: owner.workspaceId });
    if (!monitor || monitor.completed || !sameOwner(monitor, owner)) throw new Error(stale);
  };
  need();
  await checkAssignment();
  need();
  const snapshot = await host.backend.call<AssistantTaskSnapshot>('assistant_tasks_list', { owner, includeDiffs: true });
  need();
  const task = reviewedTask(input, owner, snapshot);
  if (!task) throw new Error(stale);
  await checkAssignment();
  need();
  const data = task.resultData;
  return { diff: typeof data?.reviewDiff === 'string' ? data.reviewDiff : undefined, checks: data?.checkResults ?? data?.checks };
}
