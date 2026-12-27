import { assistantTasksForOwner, reopenAfterAttempts, taskThreadHint, type AssistantExecutionPane, type AssistantTask, type AssistantTaskOwner, type AssistantTaskSnapshot } from './assistantTaskModel.ts';
import type { ChatCatalog, ChatEntry, WorkerRoom } from './chatCatalog.ts';
import type { Pane, Workspace } from './types.ts';
import { workspaceHost } from './hostSession.ts';

export interface AssistantOwnerRegistry {
  owner: AssistantTaskOwner;
  revision: number;
  panes: Record<string, AssistantExecutionPane>;
  registeredChildIds: string[];
  tombstonedChildIds: string[];
  snapshot?: AssistantTaskSnapshot;
  observedAt?: number;
  authenticatedHostId?: string;
}
export interface AssistantRegistryState { owners: Record<string, AssistantOwnerRegistry> }
export type AssistantVisiblePane = Pane & WorkerRoom & Partial<Pick<AssistantExecutionPane, 'participants' | 'options' | 'started' | 'assistantTaskId' | 'hostId' | 'executionPath'>>;

export function emptyAssistantRegistry(): AssistantRegistryState { return { owners: {} }; }

/** Limit the view to monitor assignments that are current for each project. */
export function currentAssistantRegistry(state: AssistantRegistryState, owners: Record<string, AssistantTaskOwner>): AssistantRegistryState {
  return {
    owners: Object.fromEntries(Object.entries(state.owners).filter(([, entry]) => {
      const owner = owners[entry.owner.workspaceId];
      return !!owner && entry.owner.workspaceId === owner.workspaceId && entry.owner.cwd === owner.cwd
        && entry.owner.hostId === owner.hostId && entry.owner.conversationId === owner.conversationId;
    })),
  };
}

/** Resolve a worker link only through its exact current project monitor owner. */
export function assistantPaneForOwner(state: AssistantRegistryState, paneId: string, owner: AssistantTaskOwner | undefined): AssistantExecutionPane | null {
  if (!owner) return null;
  const entry = state.owners[ownerKey(owner)];
  if (!entry || entry.owner.workspaceId !== owner.workspaceId || entry.owner.cwd !== owner.cwd
    || entry.owner.hostId !== owner.hostId || entry.owner.conversationId !== owner.conversationId) return null;
  return entry.panes[paneId] ?? null;
}

function ownerKey(owner: AssistantTaskOwner): string {
  return JSON.stringify([owner.workspaceId, owner.cwd, owner.hostId, owner.conversationId]);
}

function validPane(pane: AssistantExecutionPane | undefined, execution: AssistantTaskSnapshot['executions'][number], workspaceId: string): pane is AssistantExecutionPane {
  return !!pane && pane.kind === 'chat' && pane.started === true && pane.id === execution.threadId
    && pane.workspaceId === workspaceId && pane.assistantTaskId === execution.taskId
    && typeof pane.hostId === 'string' && pane.hostId.length > 0 && typeof pane.executionPath === 'string'
    && Array.isArray(pane.participants) && !!pane.options && typeof pane.options === 'object';
}

/** Reconcile each owner's full snapshot; retain tombstones to reject stale child descriptors. */
export function reduceAssistantSnapshot(
  state: AssistantRegistryState,
  owner: AssistantTaskOwner,
  snapshot: AssistantTaskSnapshot,
  observedAt = Date.now(),
  authenticatedHostId?: string,
): AssistantRegistryState {
  assistantTasksForOwner(snapshot, owner);
  if (!Number.isFinite(snapshot.revision)) throw new Error('The assistant returned an invalid task registry revision.');
  const key = ownerKey(owner);
  const saved = state.owners[key];
  const previous = saved && (!authenticatedHostId || !saved.authenticatedHostId || saved.authenticatedHostId === authenticatedHostId) ? saved : undefined;
  if (previous && snapshot.revision < previous.revision) return state;
  // The ledger revision does not cover room changes. Even at the same
  // revision, an absent execution or descriptor must evict its cached pane.
  const panes: Record<string, AssistantExecutionPane> = {};
  const registered = new Set(previous?.registeredChildIds ?? []);
  const tombstoned = new Set(previous?.tombstonedChildIds ?? []);
  for (const execution of snapshot.executions ?? []) {
    if (execution.workspaceId !== owner.workspaceId) throw new Error('The assistant returned a child thread for a different project.');
    const pane = execution.pane;
    if (pane) {
      if (!validPane(pane, execution, owner.workspaceId) || pane.hostId !== owner.hostId) throw new Error('The assistant returned an invalid child thread descriptor.');
      registered.add(pane.id);
    }
    if (execution.tombstonedAtMs != null) {
      tombstoned.add(execution.threadId);
      delete panes[execution.threadId];
      continue;
    }
    if (pane && !tombstoned.has(pane.id)) panes[pane.id] = pane;
  }

  return {
    owners: {
      ...state.owners,
      [key]: {
        owner, revision: snapshot.revision, panes,
        snapshot, observedAt, authenticatedHostId: authenticatedHostId ?? previous?.authenticatedHostId,
        registeredChildIds: [...registered], tombstonedChildIds: [...tombstoned],
      },
    },
  };
}

type WorkerPane = Pick<AssistantVisiblePane, 'id' | 'workspaceId' | 'hostId'> & WorkerRoom;

function taskFor(entry: AssistantOwnerRegistry, pane: WorkerPane) {
  return entry.snapshot?.tasks.find(task => task.id === pane.assistantTaskId && (!task.executionThreadId || task.executionThreadId === pane.id));
}

export function assistantTaskOfPane(state: AssistantRegistryState, pane: WorkerPane): AssistantTask | undefined {
  if (!pane.assistantTaskId) return undefined;
  const entry = Object.values(state.owners).find(({owner, panes}) => owner.hostId === pane.hostId && owner.workspaceId === pane.workspaceId &&
    panes[pane.id]?.assistantTaskId === pane.assistantTaskId);
  return entry && taskFor(entry, pane);
}

export function jobThreadProps(state: AssistantRegistryState, pane: WorkerPane): { composerHint?: string | null; jobReopenAfter?: number | null; jobAttempt?: number } {
  if (!pane.assistantTaskId) return {};
  const task = assistantTaskOfPane(state, pane);
  const attempt = task?.attempts?.length ?? pane.assistantTaskAttempts ?? 0;
  const reopen = task ? reopenAfterAttempts(task) : pane.assistantTaskReopenable && attempt > 0 ? attempt : null;
  return { composerHint: taskThreadHint(task), jobReopenAfter: reopen, jobAttempt: attempt };
}

function workerPermissions(row?: ChatEntry, task?: AssistantTask): WorkerRoom {
  const current = row && !row.archived && !row.trashedAt && !row.assistantTaskLinked && !row.assistantTaskHidden
    && (!task || (row.assistantTaskId === task.id && row.assistantTaskStatus === task.status &&
      row.assistantTaskMode === task.mode && task.resultData?.deletedAtMs == null && task.resultData?.archivedAtMs == null));
  return {
    assistantTaskCanRemoveOriginal: current ? row.assistantTaskCanRemoveOriginal : undefined,
    assistantTaskSettledReadOnlyReview: current ? row.assistantTaskSettledReadOnlyReview : undefined,
  };
}

function listedWorker(row: ChatEntry): WorkerRoom {
  const {assistantTaskId, assistantTaskMode, assistantTaskStatus, assistantTaskWorkers, assistantTaskHidden, assistantTaskLinked, assistantTaskAttempts, assistantTaskReopenable} = row;
  return {assistantTaskId, assistantTaskMode, assistantTaskStatus, assistantTaskWorkers, assistantTaskHidden, assistantTaskLinked, assistantTaskAttempts, assistantTaskReopenable,
    ...workerPermissions(row)};
}

export function mergeAssistantPanes(
  humanPanes: readonly AssistantVisiblePane[], state: AssistantRegistryState, workspaces: readonly Workspace[] = [],
  catalog?: ChatCatalog, allowOtherMachines = false,
): AssistantVisiblePane[] {
  const routes = new Map(workspaces.map(workspace => [workspace.id, workspaceHost(workspace)]));
  const key = (host: string, id: string) => JSON.stringify([host, id]);
  const workers = new Map<string, AssistantVisiblePane>();
  const listed = new Map<string, ChatEntry>();
  const deleted = new Set<string>();
  const registered = new Set<string>();
  for (const [host, list] of Object.entries(catalog?.hosts ?? {})) {
    for (const row of list.rooms) if (row.kind === 'work') listed.set(key(host, row.id), row);
    for (const id of list.deletedThreads ?? []) deleted.add(key(host, id));
  }
  for (const entry of Object.values(state.owners)) {
    for (const id of entry.tombstonedChildIds) deleted.add(key(entry.owner.hostId, id));
    for (const id of entry.registeredChildIds) registered.add(key(entry.owner.hostId, id));
    for (const pane of Object.values(entry.panes)) {
      const task = taskFor(entry, pane);
      const route = key(pane.hostId, pane.id);
      const row = listed.get(route);
      workers.set(route, task ? {
        ...pane, assistantTaskMode: task.mode, assistantTaskStatus: task.status, assistantTaskWorkers: task.workers,
        ...workerPermissions(row, task),
        assistantTaskHidden: !!task.lineage?.assistant && task.destination?.newThread === false,
      } : pane);
    }
  }
  const visible: AssistantVisiblePane[] = [];
  const seen = new Set<string>();
  for (const base of humanPanes) {
    const host = base.hostId ?? routes.get(base.workspaceId);
    const route = host && key(host, base.id);
    const row = route ? listed.get(route) : undefined;
    const worker = route ? workers.get(route) : undefined;
    if (base.kind === 'chat' && host && route && (worker || row?.assistantTaskId || registered.has(route))) {
      if (deleted.has(route) || (!worker && !row?.assistantTaskId)) continue;
      if (worker && (!row?.assistantTaskId || row.assistantTaskId === worker.assistantTaskId)) {
        visible.push({...base, ...worker, ...(row?.assistantTaskLinked && { assistantTaskLinked: true }), ...(row?.titleExplicit && { title: row.title })});
      } else if (row) {
        visible.push({...base, ...listedWorker(row), hostId: host, executionPath: row.cwd ?? base.mount, started: true});
      }
      workers.delete(route);
    } else visible.push(base);
    seen.add(base.id);
  }
  for (const pane of workers.values()) {
    if ((!allowOtherMachines && seen.has(pane.id)) || (pane.hostId && deleted.has(key(pane.hostId, pane.id)))) continue;
    visible.push(pane);
    seen.add(pane.id);
  }
  return visible;
}
