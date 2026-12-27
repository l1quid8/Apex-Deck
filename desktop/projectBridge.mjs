import { isDeepStrictEqual as same } from 'node:util';
import { changed, checkBinding, createPreparation, findTask, present, remoteText, validateTask } from './projectBinding.mjs';

const stages = {
  proposed: 'proposed', needs_clarification: 'paused', queued: 'queued', running: 'running',
  needs_you: 'paused', ready_for_review: 'review', applying: 'running', done: 'done',
  interrupted: 'paused', failed: 'failed', cancelled: 'cancelled',
};
const question = task => task.resultData?.pendingQuestions?.find(q => present(q?.request) && q.questions?.length === 1 && !q.questions[0].multi_select);
const sameTarget = (a, b) => ['state', 'taskId', 'threadId', 'runId', 'questionId', 'taskRevision'].every(key => a[key] === b[key]);
const progressedAttempt = (before, now) => before.taskRevision < now.taskRevision &&
  before.taskId === now.taskId && before.threadId === now.threadId && before.runId === now.runId &&
  !!now.threadId && !!now.runId && !['done','cancelled','failed'].includes(now.state);
const jobSource = ({ id, grantId, eventId, messageId, request, mode, context }) => ({ id, grantId, eventId, messageId, request, mode, context });
const clean = (value, binding) => {
  if (!present(value)) return undefined;
  let text = value.trim();
  for (const root of [binding.identity.real, binding.owner.cwd]) text = text.replaceAll(root, '[project]');
  text = text.replace(/(?:^|\s)(?:(?:\/(?:Users|home|var|private|Volumes|tmp)\/)|(?:[a-zA-Z]:\\))\S+/gu, ' [local path]');
  let bytes = 0, result = '';
  for (const c of text) {
    bytes += Buffer.byteLength(c);
    if (bytes > 3997) return result + '…';
    result += c;
  }
  return result;
};
function reviewableReport(task) {
  const attempt = task.attempts.at(-1);
  return task.mode === 'read_only' && task.status === 'ready_for_review' && task.executionThreadId && attempt?.runId &&
    attempt.finishedAtMs && attempt.reviewRevision === task.revision && present(task.result) && attempt.result === task.result &&
    !task.resultData?.pendingApprovals?.length && !task.resultData?.pendingQuestions?.length;
}
export function taskStatus(task, binding) {
  let state = stages[task.status];
  if (!state) throw changed();
  const attempt = task.attempts.at(-1);
  const view = { state, taskId: task.id, taskRevision: task.revision };
  if (task.executionThreadId) view.threadId = task.executionThreadId;
  if (attempt?.runId) view.runId = attempt.runId;
  const ask = question(task);
  if (task.desiredState === 'cancelled' && state !== 'cancelled') {
    view.state = 'running';
    view.summary = 'Stopping the worker. Waiting for confirmation.';
  } else if (task.desiredState === 'paused' && !['done','cancelled','failed'].includes(state)) {
    view.state = 'paused';
    view.summary = 'Paused on the original computer.';
  } else if (task.status === 'needs_you' && ask && view.runId && view.threadId) {
    const first = ask.questions[0];
    view.state = 'question';
    view.questionId = ask.request;
    view.summary = clean([first.question, ...(first.options ?? []).map(o => o.label)].join('\n'), binding);
  } else if (state === 'review' || state === 'done') {
    if (state === 'review' && task.mode === 'read_only' && !reviewableReport(task)) return view;
    const summary = clean(task.result ?? attempt?.result, binding);
    if (summary) view.summary = summary;
  } else if (state === 'paused') view.summary = 'Open this job on the original computer to review the next step.';
  return view;
}

function reviewAction(job, task, status, stopped) {
  const bound = { owner: task.owner, taskId: task.id, revision: task.revision };
  const act = (action, label, more = {}) => ({ cmd: 'assistant_task_action', args: { ...bound, action, ...more }, label });
  if (!job.pending && status.state === 'proposed') return act('approve', 'Approve and start', { destination: task.destination, mode: task.mode });
  if (!job.pending && status.state === 'review' && job.mode === 'readOnly' && reviewableReport(task)) {
    return { ...act('review', 'Mark reviewed'), report: task.result };
  }
  if (!job.pending) return null;
  const { kind, text: raw } = job.pending.control;
  const text = present(raw) ? remoteText(raw, job.pending.id, []) : raw;
  if (kind === 'cancel') return act('cancel', 'Cancel this job');
  if (!present(text) || Buffer.byteLength(text) > 4000) return null;
  if (kind === 'answer' && status.state === 'question') {
    return { cmd: 'room_answer', args: { id: status.threadId, request: status.questionId, answers: [[text]] }, label: 'Send answer' };
  }
  if (kind === 'requestChanges' && status.state === 'review') return act('request_changes', 'Request changes', { text });
  if (kind === 'followUp' && status.threadId && status.runId) {
    if (stopped) return act('continue', 'Send follow-up', { text });
    if (status.state === 'running' && task.status === 'running' && !task.attempts.at(-1)?.finishedAtMs &&
        !task.resultData?.pendingApprovals?.length && !task.resultData?.pendingQuestions?.length &&
        !['cancelled', 'paused'].includes(task.desiredState)) return act('steer', 'Stop current turn');
  }
  return null;
}

export function createProjectBridge({ read, save, connected, local, remote, authorize, confirm }) {
  function guard(link) {
    if (read(link.grantId) !== link || link.revoking || !connected(link)) throw changed();
  }
  async function exchange(link, request) {
    guard(link);
    const result = await remote(link, request);
    guard(link);
    return result;
  }
  async function current(link, job) {
    const fresh = await exchange(link, { kind: 'poll' });
    if (fresh.kind !== 'work' || !same(job, fresh.job)) throw changed();
  }
  function persist(link, fields) {
    guard(link);
    const updated = { ...link, ...fields };
    save(updated);
    guard(updated);
    return updated;
  }
  async function report(link, job, snapshot, resolvedControl) {
    if (!same(snapshot, job.snapshot) || resolvedControl) {
      const receipt = await exchange(link, { kind: 'report', jobId: job.id, revision: job.revision, snapshot, resolvedControl });
      if (receipt.kind !== 'accepted') throw changed();
    }
    return { state: snapshot.state, summary: snapshot.summary };
  }
  async function release(link, job, status, summary) {
    const keep = ['question','review','done'].includes(status.state) && status.summary;
    const result = await report(link, job, keep ? status : { ...status, summary }, job.pending.id);
    if (link.receipt.action) persist(link, { receipt: { ...link.receipt, action: null } });
    return result;
  }
  async function sync(link, review = false, expected) {
    guard(link);
    const reply = await exchange(link, { kind: 'poll' });
    if (reply.kind !== 'work') {
      if (reply.kind === 'idle' && link.receipt) persist(link, { receipt: null });
      if (expected && reply.kind !== 'revoked') throw changed();
      return { state: reply.kind };
    }
    const { job } = reply;
    if (expected && (!review || job.id !== expected.jobId || job.revision !== expected.revision ||
        Boolean(job.pending) !== expected.pending)) throw changed();
    if (job.grantId !== link.grantId || !Number.isSafeInteger(job.revision)) throw changed();
    const source = jobSource(job);
    const call = await local(link);
    guard(link);
    const { snapshot, monitor } = await checkBinding(call, link.binding);
    guard(link);
    if (!link.receipt || link.receipt.source.id !== job.id) {
      if (job.snapshot.taskId || job.snapshot.state !== 'waiting') throw changed();
      if (job.pending?.control.kind === 'cancel') return report(link, job, { state: 'cancelled' }, job.pending.id);
      link = persist(link, { receipt: { source, input: createPreparation(link, job, monitor) } });
    }
    if (!same(link.receipt.source, source)) throw changed();
    let task;
    if (!link.receipt.taskId) {
      await current(link, job);
      guard(link);
      const { task: proposed } = await call.call('assistant_handoff_prepare', link.receipt.input, undefined, () => guard(link));
      guard(link);
      task = validateTask(link.receipt, proposed);
      link = persist(link, { receipt: { ...link.receipt, taskId: task.id } });
    } else task = findTask(link.receipt, snapshot);
    if (task.executionThreadId && !link.receipt.threadId) {
      link = persist(link, { receipt: { ...link.receipt, threadId: task.executionThreadId } });
    }
    let status = taskStatus(task, link.binding);
    const held = link.receipt.action;
    const cancelling = job.pending?.control.kind === 'cancel' && held?.controlId !== job.pending.id;
    const stopped = job.pending && held?.stopped && sameTarget(held.before, job.snapshot) && sameTarget(held.stopped, status) &&
      task.status === 'interrupted' && (cancelling || (held.controlId === job.pending?.id && same(held.steer, job.pending.control)));
    if (held && !stopped && !cancelling) {
      if (held.steer && job.pending) {
        return release(link, job, status, 'The stop wasn’t confirmed for this turn. Check the project computer. No follow-up was sent.');
      }
      const moved = !sameTarget(status, held.before);
      if (!moved && !held.accepted) {
        status = { ...status, state: 'uncertain', summary: 'The computer did not confirm this action. Inspect the original job before continuing.' };
        delete status.questionId;
      }
      if (!moved && held.accepted && !held.controlId) return { state: 'running', summary: 'Waiting for the project to confirm its new status.' };
      const resolved = held.controlId && held.controlId === job.pending?.id ? held.controlId : undefined;
      if (!moved && !held.accepted && !resolved && job.pending) {
        return report(link, job, status, job.pending.id);
      }
      const result = await report(link, job, status, resolved);
      if (moved || held.accepted) persist(link, { receipt: { ...link.receipt, action: null } });
      return result;
    }
    if (job.pending && !stopped && !sameTarget(job.snapshot, status) &&
        !(cancelling && progressedAttempt(job.snapshot, status))) {
      return release(link, job, status, 'The local job changed. Check its latest status before responding again.');
    }
    const action = reviewAction(job, task, status, stopped);
    if (expected && job.mode === 'readOnly' && job.snapshot.state === 'review' && !job.pending && !action) throw changed();
    if (job.pending && !action) {
      return release(link, job, status, 'This step needs attention in the original project.');
    }
    if (!job.pending && status.state === 'running' && sameTarget(status, job.snapshot) && !status.summary && job.snapshot.summary) {
      status.summary = job.snapshot.summary;
    }
    const result = job.pending ? { state: status.state, summary: stopped ? 'The current turn stopped. Review the next step here.' : status.summary }
      : await report(link, job, status);
    if (!action) return result;
    const detail = { ...result, review: action.label, text: job.pending?.control.text ?? job.request };
    if (!review || (!expected && action.args.action === 'review') || (!job.pending && !same(status, job.snapshot))) return detail;
    const approved = await confirm({ link, job, task, action, status });
    guard(link);
    if (approved === 'decline' && job.pending) {
      return release(link, job, status, 'This response was declined on the original computer.');
    }
    if (approved !== 'accept') return detail;
    const now = await checkBinding(call, link.binding);
    guard(link);
    const verified = findTask(link.receipt, now.snapshot);
    const latest = taskStatus(verified, link.binding);
    if (!same(status, latest) || !same(action, reviewAction(job, verified, latest, stopped))) throw changed();
    await current(link, job);
    let mutation = { before: status, controlId: job.pending?.id, accepted: false };
    if (action.args.action === 'steer') mutation.steer = job.pending.control;
    link = persist(link, { receipt: { ...link.receipt, action: mutation } });
    try {
      const response = await call.call(action.cmd, action.args, async frame => {
        const authorized = await authorize(frame);
        await current(link, job);
        return authorized;
      }, () => guard(link));
      if (mutation.steer) {
        guard(link);
        const receipt = validateTask(link.receipt, response);
        const settled = taskStatus(receipt, link.binding);
        if (receipt.status !== 'interrupted' || settled.taskId !== status.taskId || settled.threadId !== status.threadId ||
            settled.runId !== status.runId || settled.taskRevision <= status.taskRevision ||
            !receipt.attempts.at(-1)?.finishedAtMs) throw changed();
        mutation = { ...mutation, stopped: settled };
      }
    } catch (error) {
      if (error.refused && job.pending) {
        return release(link, job, status, 'The project computer refused this request. Check its status and version before trying again.');
      }
      if (error.refused) persist(link, { receipt: { ...link.receipt, action: null } });
      throw error;
    }
    persist(link, { receipt: { ...link.receipt, action: { ...mutation, accepted: true } } });
    if (mutation.stopped) return { state: 'paused', summary: 'The current turn stopped. Review your follow-up here.', review: 'Send follow-up', text: job.pending.control.text };
    return { state: 'submitted', summary: 'Waiting for confirmation from the original project.' };
  }
  return { sync };
}
