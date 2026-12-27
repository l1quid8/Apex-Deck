import { randomUUID } from 'node:crypto';
import { executeStep, grantFolder } from './machineFiles.mjs';
import { runTextEditSelection } from './textEditSelection.mjs';

const matches = (a, b) => a && b && a.ownerId === b.ownerId && a.assistantId === b.assistantId &&
  a.routeId === b.routeId && a.hostId === b.hostId;
const ids = ({ taskId, attemptId, actionId }) => ({ taskId, attemptId, actionId });
const valid = value => typeof value === 'string' && value.length > 0 && value.length <= 256;

export function createMachineService({ store, route, connect, localId, availability, name, changed = () => {},
  selection, execute = executeStep, schedule = setTimeout }) {
  let grant = null, connection, work, timer, enrolling, loaded = false, exited = false;
  let controller = new AbortController(), sharing, canReview = false;
  let state = 'off';

  const active = () => !!grant?.enabled && !exited;
  const update = next => {
    if (next === state) return;
    changed(active(), next);
    state = next;
  };
  const persist = next => { store.save(next); grant = next; };
  const patch = fields => persist({ ...grant, ...fields });
  function check(target, signal) {
    if (signal.aborted || signal !== controller.signal || exited || availability() !== 'ready') throw new Error('Unlock this computer and try again.');
    const remote = route(target.routeId);
    if (!remote || remote.transport !== 'paired' || remote.tier !== 'full' || remote.daemonHostId !== target.ownerId ||
        !valid(target.hostEndpointId) || remote.hostEndpointId !== target.hostEndpointId || remote.daemonHostId === target.hostId) {
      throw new Error('Pair this computer with the selected host and allow full access.');
    }
    return remote;
  }
  async function verified(target, signal) {
    check(target, signal);
    if (await localId(signal) !== target.hostId) throw new Error('This computer’s identity changed. Remove the link and start again.');
    const remote = check(target, signal);
    if (!connection?.connected) {
      const opened = await connect(remote, signal);
      if (signal.aborted || signal !== controller.signal) { opened.close(); throw new Error('Folder access stopped.'); }
      connection = opened;
    }
    check(target, signal);
    return connection;
  }
  function reset(availability) {
    sharing?.abort();
    canReview = false;
    clearTimeout(timer);
    const prior = connection;
    connection = undefined;
    const previous = controller;
    controller = new AbortController();
    if (availability && prior?.connected && grant?.linked) {
      void prior.request(grant, { kind: 'poll', availability }).catch(() => {}).finally(() => {
        prior.close();
        previous.abort();
      });
    } else {
      prior?.close();
      previous.abort();
    }
  }
  const later = delay => {
    clearTimeout(timer);
    if (!exited && availability() === 'ready' && (active() || grant?.revoking)) timer = schedule(tick, delay);
  };
  async function deliver(session, checkNow) {
    const { pending } = grant;
    checkNow();
    const reply = await session.request(grant, { kind: 'result', ...ids(pending), outcome: pending.outcome });
    checkNow();
    if (reply?.kind === 'accepted' || reply?.kind === 'discarded') patch({ pending: null });
    else if (reply?.kind === 'blocked') update('blocked');
    else throw new Error('Waiting for the host to record this result.');
  }
  async function runStep(session, reservation, ensure) {
    const attempt = ids(reservation);
    if (!Object.values(attempt).every(valid) || !['read', 'search'].includes(reservation.step?.kind)) {
      throw new Error('This computer cannot run the requested operation.');
    }
    const extend = async kind => {
      const sent = performance.now();
      const result = await session.request(grant, { kind, ...attempt });
      if (result?.kind !== 'started') return null;
      if (!Number.isSafeInteger(result.leaseMs) || result.leaseMs <= 0 || result.leaseMs > 30_000) throw new Error('Invalid read deadline.');
      return sent + result.leaseMs;
    };
    let deadline = await extend('start');
    ensure();
    if (deadline === null) return;
    const recheck = () => {
      ensure();
      if (!session.connected || deadline <= performance.now()) throw new Error('The read expired.');
    };
    recheck();
    const pending = { ...attempt, startedAt: Date.now() };
    patch({ pending });
    let renew, inFlight = false, done = false;
    const progress = async () => {
      if (done || inFlight) return;
      inFlight = true;
      try {
        recheck();
        deadline = await extend('progress') ?? 0;
      } catch { deadline = 0; }
      finally { inFlight = false; }
    };
    let outcome;
    try {
      renew = setInterval(progress, 10000);
      outcome = await execute(grant, reservation, recheck);
    } catch {
      recheck();
      outcome = { kind: 'failed', message: 'Couldn’t read that file. Check the approved folder or attach a copy.' };
    } finally { done = true; clearInterval(renew); }
    ensure();
    patch({ pending: { ...pending, outcome } });
    if (session.connected) await deliver(session, ensure);
  }
  async function pass(signal) {
    const target = grant;
    const reconnect = !connection?.connected;
    const session = await verified(target, signal);
    const ensure = () => {
      check(target, signal);
      if (grant?.grantId !== target.grantId || (!grant.enabled && !grant.revoking)) throw new Error('Folder access stopped.');
    };
    if (reconnect || target.revoking) {
      const review = await session.request(target, { kind: 'review' });
      ensure();
      if (review?.kind !== 'review') throw new Error('Update the paired host.');
      if (target.revoking && review.linked) {
        const ack = await session.request(target, { kind: 'revoke' });
        ensure();
        if (ack?.kind !== 'accepted') throw new Error('Removal has not been confirmed.');
      }
      if (target.revoking || !review.linked) {
        persist(null);
        reset();
        update('off');
        return;
      }
      if (!review.allowed) { update('blocked'); return; }
    }
    const textEdit = name === 'Mac' && session.selection && selection && await selection.available(target, signal);
    ensure();
    const next = await session.request(target, textEdit ? { kind: 'pollTextEdit' } : { kind: 'poll', availability: 'ready' });
    ensure();
    canReview = !!textEdit && next?.kind !== 'blocked';
    if (next?.kind === 'blocked') { update('blocked'); return; }
    if (!['idle', 'reserved'].includes(next?.kind)) throw new Error('Unexpected machine status.');
    update('running');
    if (target.pending?.outcome) return deliver(session, ensure);
    if (next.kind === 'reserved' && next.step?.kind === 'textEdit') {
      const attempt = ids(next);
      if (!textEdit || Object.keys(next.step).length !== 1 || !Object.values(attempt).every(valid)) {
        throw new Error('TextEdit sharing is not available.');
      }
      sharing = new AbortController();
      try {
        const resume = target.pending?.selection && target.pending.actionId === attempt.actionId;
        patch({ pending: { ...attempt, selection: true, startedAt: Date.now() } });
        await runTextEditSelection({ session, attempt, target, selection, controller: sharing,
          ensure, resume, ownerName: route(target.routeId)?.name, show: () => update('reviewing') });
        ensure();
        patch({ pending: null });
      } finally {
        sharing.abort();
        sharing = undefined;
        if (controller.signal === signal && active()) update('running');
      }
    } else if (next.kind === 'reserved') await runStep(session, next, ensure);
    else if (target.pending) patch({ pending: null });
  }
  function tick() {
    if (work?.signal === controller.signal) return work.pending;
    if (exited || (!active() && !grant?.revoking)) return;
    const { signal } = controller;
    const pending = pass(signal).catch(() => {
      if (signal.aborted || signal !== controller.signal) return;
      reset();
      update(availability() === 'ready' ? (grant?.revoking ? 'removing' : 'disconnected') : availability());
    }).finally(() => {
      if (work?.pending !== pending) return;
      work = undefined;
      later(state === 'disconnected' ? 12000 : 5000);
    });
    work = { signal, pending };
    return pending;
  }

  function status(ref) {
    if (!grant) return { state: 'off' };
    if (!matches(ref, grant)) return { state: 'other' };
    return { state, folder: grant.folder?.root, ...(canReview ? { textEdit: true } : {}) };
  }
  async function start(ref, confirm) {
    if (enrolling || (grant && (!matches(ref, grant) || grant.enabled || grant.revoking))) {
      throw new Error('Stop and remove the current folder grant before choosing another.');
    }
    if (!loaded || ![ref?.ownerId, ref?.assistantId, ref?.routeId, ref?.hostId].every(valid)) throw new Error('Check the selected host.');
    enrolling = ref.routeId;
    reset();
    const { signal } = controller;
    const target = grant ?? { ownerId: ref.ownerId, assistantId: ref.assistantId, routeId: ref.routeId, hostId: ref.hostId,
      hostEndpointId: route(ref.routeId)?.hostEndpointId, grantId: randomUUID(), name };
    try {
      const session = await verified(target, signal);
      const review = await session.request(target, { kind: 'review' });
      const host = check(target, signal);
      if (review?.kind !== 'review' || !review.allowed) throw new Error('The selected Alfred is unavailable or set to local only.');
      if (review.existing && !review.linked) throw new Error('Remove the old computer link first.');
      if (grant?.linked && !review.linked) throw new Error('The grant was removed. Remove this saved folder and choose it again.');
      const chosen = await confirm({ assistant: review.name, host: host.name, folder: grant?.folder?.root });
      check(target, signal);
      if (!chosen) throw new Error('Folder selection cancelled.');
      const folder = await grantFolder(chosen.root);
      if (chosen.identity !== folder.identity || chosen.root !== folder.root || (grant && (folder.identity !== grant.folder.identity || folder.root !== grant.folder.root))) {
        throw new Error('That folder changed. Remove access and select it again.');
      }
      const current = await verified(target, signal);
      check(target, signal);
      if (!grant) persist({ ...target, enabled: false, linked: false, folder });
      if (!review.linked) {
        const response = await current.request(target, { kind: 'link', name });
        check(target, signal);
        if (response?.kind !== 'accepted') throw new Error('The paired host did not accept this grant.');
      }
      patch({ enabled: true, linked: true });
      update('connecting');
      later(0);
      return status(ref);
    } catch (error) {
      if (!signal.aborted && controller.signal === signal) { reset(); update(grant ? 'stopped' : 'off'); }
      throw error;
    } finally { enrolling = undefined; }
  }
  function stop(ref, remove = false) {
    if (ref && !matches(ref, grant)) throw new Error('The selected computer changed.');
    reset(remove ? undefined : 'stopped');
    if (grant) {
      grant = remove ? { ...grant, enabled: false, revoking: true, folder: null, pending: null } : { ...grant, enabled: false };
      try { store.save(grant); }
      catch {
        try { persist(null); }
        finally { update(grant ? 'stopped' : 'off'); }
        throw new Error('Folder access stopped. Remove the link from the paired host before choosing a folder again.');
      }
    }
    update(grant?.revoking ? 'removing' : grant ? 'stopped' : 'off');
    later(0);
    return status(ref);
  }
  function power() {
    const mode = availability();
    if (mode !== 'ready') {
      reset(mode);
      if (active()) update(mode);
      return;
    }
    if (!loaded) {
      grant = store.load();
      loaded = true;
    }
    if (grant) update(grant.revoking ? 'removing' : active() ? 'connecting' : 'stopped');
    later(0);
  }
  return {
    active, status, start, stop, power,
    stopSelection: () => sharing?.abort(),
    loaded: () => loaded,
    prepareRemoval(id) {
      if (grant?.routeId !== id && enrolling !== id) return;
      if (grant) store.save(null);
      return {
        rollback() { if (grant) store.save(grant); },
        commit() { reset(); grant = null; update('off'); },
      };
    },
    shutdown() {
      exited = true;
      reset('stopped');
      update('stopped');
    },
  };
}
