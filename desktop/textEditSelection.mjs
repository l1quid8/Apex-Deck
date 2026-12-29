import { verifiedCalls } from './verifiedCalls.mjs';

const stopped = () => new Error('TextEdit sharing ended.');

export function createTextEditSelection({ open, attest }) {
  let cached;
  async function request(hostId, request, signal, guard) {
    const wire = await verifiedCalls({
      open, hostId, signal, timeoutMs: request.scope?.leaseMs ?? 6500, capability: 'alfred_selection_v1',
    });
    try { return await wire.call('alfred_selection', { request }, attest, guard); }
    finally { wire.close(); }
  }
  return {
    async available(target, signal) {
      if (cached?.signal === signal && cached.hostId === target.hostId && performance.now() < cached.until) return cached.value;
      let value = false;
      try { value = (await request(target.hostId, { kind: 'check' }, signal))?.available === true; }
      catch {}
      cached = { signal, hostId: target.hostId, value, until: performance.now() + 15000 };
      return value;
    },
    async review(scope, signal, guard) {
      const answer = await request(scope.hostId, { kind: 'review', scope }, signal, guard);
      guard();
      if (typeof answer?.text !== 'string' || !answer.text.trim() || Buffer.byteLength(answer.text) > 512 ||
          /[\p{Cf}\p{Cc}\p{Zl}\p{Zp}]/u.test(answer.text.replaceAll('\n', ''))) throw stopped();
      return answer.text;
    },
  };
}

function label(name, fallback) {
  if (typeof name !== 'string') return fallback;
  return Array.from(name.replace(/[\p{Cf}\p{Cc}\p{Zl}\p{Zp}]/gu, ' ').trim()).slice(0,40).join('') || fallback;
}

export async function runTextEditSelection({ session, attempt, target, selection, controller, ensure, resume, show, ownerName }) {
  const { signal } = controller;
  const call = (kind, fields) => session.request(target, { kind, ...attempt, ...fields });
  const issued = performance.now();
  const start = await call('start');
  ensure();
  if (start?.kind !== 'started') return;
  if (!Number.isSafeInteger(start.leaseMs) || start.leaseMs <= 0 || start.leaseMs > 30_000) throw stopped();
  const deadline = issued + start.leaseMs;
  const guard = () => {
    ensure();
    if (!session.connected || signal.aborted || performance.now() >= deadline) throw stopped();
  };
  let progress;
  const live = () => progress ??= (async () => {
    guard();
    const check = await call('progress');
    guard();
    if (check?.kind !== 'started' || check.deadlineAt !== start.deadlineAt) throw stopped();
  })().finally(() => { progress = undefined; });
  const monitor = setInterval(() => {
    try { guard(); } catch { controller.abort(); }
  }, 150);
  const refresh = setInterval(() => void live().catch(() => controller.abort()), 1000);
  const timeout = setTimeout(() => controller.abort(), Math.max(0, deadline - performance.now()));
  let outcome = { kind: 'stopped' };
  try {
    guard();
    if (!resume) {
      show();
      const { ownerId, assistantId, hostEndpointId, hostId, grantId } = target;
      const review = await session.request(target, { kind: 'review' });
      guard();
      if (review?.kind !== 'review' || !review.allowed || !review.linked) throw stopped();
      const scope = { ownerId, assistantId, hostEndpointId, hostId, grantId, ...attempt,
        ownerName: label(ownerName, 'Paired host'), assistantName: label(review.name, 'Alfred'),
        leaseMs: Math.floor(deadline - performance.now()) };
      const text = await selection.review(scope, signal, guard);
      guard();
      if (progress) await progress;
      await live();
      guard();
      outcome = { kind: 'selection', text };
    }
  } catch {
    controller.abort();
  } finally {
    clearInterval(monitor);
    clearInterval(refresh);
    clearTimeout(timeout);
  }
  ensure();
  if (!session.connected) throw stopped();
  if (outcome.kind === 'selection') guard();
  const result = await call('result', { outcome });
  if (!['accepted', 'discarded'].includes(result?.kind)) throw stopped();
}
