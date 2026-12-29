import fs from 'node:fs/promises';
import path from 'node:path';
import { isDeepStrictEqual as same } from 'node:util';
import { randomUUID } from 'node:crypto';

export const capability = 'alfred_remote_projects_v1';
export const present = value => typeof value === 'string' && value.trim() !== '';
const label = value => present(value) && Buffer.byteLength(value) <= 200 && !/[\u0000-\u001f\u007f/\\]/u.test(value);
export const changed = () => new Error('The project, worker or computer changed. Review the link again on this computer.');
const one = rows => {
  if (rows.length !== 1) throw changed();
  return rows[0];
};

async function folder(root) {
  const real = await fs.realpath(root);
  const stat = await fs.stat(real, { bigint: true });
  if (!stat.isDirectory() || !stat.ino) throw changed();
  return { real, device: String(stat.dev), file: String(stat.ino) };
}

const ownerOf = ({ workspaceId, cwd, hostId, conversationId }) => ({ workspaceId, cwd, hostId, conversationId });
export const selection = ({ owner, threadId, profile }) => ({
  workspaceId: owner.workspaceId, conversationId: owner.conversationId, threadId, workerId: profile.id,
});
const isHome = (hostId, id) => hostId === 'local' || hostId === id;

export async function candidates(local, filter) {
  const session = await local.call('session_load', {});
  const monitors = await local.call('monitor_list', {});
  const offers = [];
  for (const workspace of session?.workspaces ?? []) {
    if (workspace.hidden || !label(workspace.name) || !path.isAbsolute(workspace.path) ||
        !isHome(workspace.hostId ?? 'local', local.hostId) || (filter && filter.workspaceId !== workspace.id)) continue;
    const monitor = monitors.find(m => m.workspaceId === workspace.id && isHome(m.hostId, local.hostId));
    if (!monitor || monitor.completed || !present(monitor.conversationId) || !Number.isSafeInteger(monitor.revision)) continue;
    const owner = ownerOf(monitor);
    let identity;
    try {
      identity = await folder(owner.cwd);
      if (!same(identity, await folder(workspace.path))) continue;
    } catch { continue; }
    const snapshot = await local.call('assistant_tasks_list', { owner, includeDiffs: false });
    if (snapshot.workspaceId !== owner.workspaceId || snapshot.project?.hostId !== local.hostId ||
        snapshot.project.workspaceId !== owner.workspaceId || !same(identity, await folder(snapshot.project.cwd))) continue;
    for (const thread of snapshot.routingThreads ?? []) {
      const pane = session.panes?.find(p => p.id === thread.id && p.workspaceId === workspace.id && p.kind === 'chat' && !p.archived);
      if (!pane || !isHome(pane.hostId ?? 'local', local.hostId)) continue;
      for (const profile of thread.workers) {
        if (!label(profile.display_name) || !present(profile.id) || snapshot.namedOnlyWorkerIds?.includes(profile.id)) continue;
        const binding = {
          computerId: local.hostId, owner, identity, project: workspace.name, threadId: thread.id,
          thread: thread.title || pane.title || thread.id, profile: structuredClone(profile), worker: profile.display_name,
        };
        if (filter && !same(selection(binding), filter)) continue;
        offers.push({ binding, snapshot, monitor });
      }
    }
  }
  return offers;
}

export function selectable({ binding }) {
  return { ...selection(binding), project: binding.project, worker: binding.worker, thread: binding.thread };
}

export async function checkBinding(local, binding) {
  if (local.hostId !== binding.computerId) throw changed();
  const found = one(await candidates(local, selection(binding)));
  if (!same(found.binding, binding)) throw changed();
  return found;
}

export function remoteText(text, messageId, context) {
  return text.replace(/^Attached (image|file|folder|video|audio): ([^\r\n]+)$/gmu, (_, kind, ref) => {
    const name = ref.split(/[\\/]/u).filter(Boolean).at(-1) || kind;
    context.push({ source: 'ownerAttachmentReference', messageId, kind, name, availableLocally: false });
    return '[Owner ' + kind + ']';
  });
}

export function createPreparation(link, job, monitor) {
  const { binding } = link;
  if (job.grantId !== link.grantId || job.id !== 'job:' + link.grantId + ':' + job.eventId ||
      !present(job.eventId) || !present(job.messageId) || !present(job.request) || Buffer.byteLength(job.request) > 16000 ||
      !(job.mode === 'readOnly' || (job.mode === 'isolated' && link.isolated)) || !Array.isArray(job.context)) throw changed();
  const context = job.context.map(quote => {
    if (!present(quote.messageId) || !['human', 'assistant'].includes(quote.role) || typeof quote.text !== 'string') throw changed();
    return { source: 'selectedMessage', hostId: link.ownerId, assistantId: link.assistantId, messageId: quote.messageId, role: quote.role, text: quote.text };
  });
  if (context.reduce((n, row) => n + Buffer.byteLength(row.text), Buffer.byteLength(job.request)) > 16000) throw changed();
  const references = [];
  for (const quote of context) quote.text = remoteText(quote.text, quote.messageId, references);
  context.push(...references);
  context.unshift({ source: 'projectRequest', hostId: link.ownerId, assistantId: link.assistantId, eventId: job.eventId, messageId: job.messageId, jobId: job.id });
  if (link.useNotes) {
    for (const kind of ['decisions', 'preferences']) {
      for (const text of monitor[kind] ?? []) {
        if (present(text)) context.push({ source: 'localProject', conversationId: monitor.conversationId, revision: monitor.revision, kind, text });
      }
    }
  }
  const originalRequest = remoteText(job.request, job.messageId, context);
  if (Buffer.byteLength(originalRequest) > 16000) throw changed();
  const receipt = 'project-' + randomUUID();
  return {
    requestId: receipt, batchId: receipt, owner: binding.owner, revision: monitor.revision,
    originalRequest, brief: originalRequest,
    destination: { threadId: binding.threadId, workers: [binding.profile.id], newThread: false },
    mode: job.mode === 'readOnly' ? 'read_only' : 'isolated', reviewCriteria: [], context,
  };
}

export function validateTask(receipt, task) {
  const prepared = receipt.input;
  if (!task || !present(task.id) || task.legacy || task.resultData?.deletedAtMs != null ||
      !same(task.owner, prepared.owner) || !same(task.destination, prepared.destination) ||
      task.workspaceId !== prepared.owner.workspaceId || task.mode !== prepared.mode ||
      task.originalRequest !== prepared.originalRequest || !Number.isSafeInteger(task.revision) ||
      (receipt.taskId && receipt.taskId !== task.id) || (receipt.threadId && receipt.threadId !== task.executionThreadId) ||
      (task.workers?.length && !same(task.workers, prepared.destination.workers))) throw changed();
  if (!receipt.taskId && (task.resultData?.requestId !== prepared.requestId || task.resultData?.batchId !== prepared.batchId)) throw changed();
  return task;
}

export function findTask(receipt, snapshot) {
  const row = one(snapshot.tasks.filter(t => t.id === receipt.taskId));
  if (row.executionThreadId && !snapshot.executions.some(e => e.taskId === row.id && e.workspaceId === row.workspaceId &&
      e.threadId === row.executionThreadId && e.mode === row.mode && e.tombstonedAtMs == null)) throw changed();
  return validateTask(receipt, row);
}
