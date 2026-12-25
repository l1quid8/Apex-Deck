import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyIntervalUpdate, runnerAttention, runnerHeaderPill } from '../src/runner/desktopHost.ts';
import { defaultLimitsForKind } from '../src/runner/types.ts';

function makeGoal(overrides = {}) {
  return {
    schemaVersion: 1,
    id: 'goal-1',
    roomId: 'room-1',
    revision: 3,
    generation: 1,
    kind: 'goal',
    phase: 'running',
    reason: 'none',
    limitKind: null,
    objective: 'Ship conversational runners',
    workers: ['worker-1'],
    checker: null,
    checkpoint: { done: 'Wired host', next: 'Run tests', blocker: null, criteria: [] },
    limits: defaultLimitsForKind('goal'),
    usage: { turns: 2, invocations: 4, costMicros: 120_000, unknownCostTurns: 0, elapsedMs: 30_000 },
    startedAt: 1_000,
    deadlineAt: 7_201_000,
    nextRunAt: null,
    pendingRequestId: null,
    dismissed: false,
    ...overrides,
  };
}

function makeLoop(overrides = {}) {
  return {
    schemaVersion: 1,
    id: 'loop-1',
    roomId: 'room-1',
    revision: 8,
    generation: 1,
    kind: 'loop',
    phase: 'scheduled',
    reason: 'none',
    limitKind: null,
    prompt: 'Watch CI status',
    intervalSeconds: 600,
    workers: ['worker-1'],
    checker: null,
    checkpoint: null,
    limits: defaultLimitsForKind('loop'),
    usage: { turns: 4, invocations: 4, costMicros: 50_000, unknownCostTurns: 0, elapsedMs: 120_000 },
    startedAt: 1_000,
    deadlineAt: 1_000 + 7 * 24 * 3600 * 1000,
    nextRunAt: 61_000,
    pendingRequestId: null,
    dismissed: false,
    ...overrides,
  };
}

test('runnerHeaderPill hides for null, dismissed, and all terminal phases', () => {
  assert.equal(runnerHeaderPill(null), null);
  assert.equal(runnerHeaderPill(makeGoal({ dismissed: true })), null);
  for (const phase of ['completed', 'ended', 'failed', 'stopped']) {
    assert.equal(runnerHeaderPill(makeGoal({ phase })), null, `goal phase ${phase} should return null`);
    assert.equal(runnerHeaderPill(makeLoop({ phase })), null, `loop phase ${phase} should return null`);
  }
});

test('the header pill names the run and where it is, without fake counts', () => {
  const criteria = [{ id: 'c1', status: 'done', evidence: [] }, { id: 'c2', status: 'pending', evidence: [] }, { id: 'c3', status: 'pending', evidence: [] }];
  assert.deepEqual(runnerHeaderPill(makeGoal()), { label: 'Goal · Working', tone: 'active' });
  assert.deepEqual(runnerHeaderPill(makeGoal({ checkpoint: { done: 'Step 1', next: 'Step 2', blocker: null, criteria } })), { label: 'Goal · 1/3', tone: 'active' });
  assert.deepEqual(runnerHeaderPill(makeLoop()), { label: 'Loop · every 10m', tone: 'active' });
  assert.deepEqual(runnerHeaderPill(makeLoop({ phase: 'running', intervalSeconds: 90 })), { label: 'Loop · every 90s', tone: 'active' });
});

test('a run you paused stays quiet, and one that needs you says why instead of its name', () => {
  assert.deepEqual(runnerHeaderPill(makeGoal({ phase: 'paused', reason: 'human' })), { label: 'Goal · Paused', tone: 'paused' });
  assert.deepEqual(runnerHeaderPill(makeLoop({ phase: 'paused', reason: 'human' })), { label: 'Loop · Paused', tone: 'paused' });
  const needs = (make, change) => runnerHeaderPill(make(change));
  assert.deepEqual(needs(makeGoal, { phase: 'waiting', reason: 'approval', pendingRequestId: 'req-1' }), { label: 'Needs you', tone: 'needs' });
  assert.deepEqual(needs(makeGoal, { phase: 'paused', reason: 'limit', limitKind: 'check_in' }), { label: 'Checking in', tone: 'needs' });
  assert.deepEqual(needs(makeLoop, { phase: 'paused', reason: 'limit', limitKind: 'check_in' }), { label: 'Checking in', tone: 'needs' });
  assert.deepEqual(needs(makeGoal, { phase: 'paused', reason: 'limit', limitKind: 'cost' }), { label: 'Out of budget', tone: 'needs' });
  assert.deepEqual(needs(makeLoop, { phase: 'paused', reason: 'limit', limitKind: 'invocations' }), { label: 'Out of calls', tone: 'needs' });
  assert.deepEqual(needs(makeGoal, { phase: 'paused', reason: 'limit', limitKind: null }), { label: 'Limit hit', tone: 'needs' });
});

test('only the tab of the run that needs you is flagged, with what it asks', () => {
  assert.equal(runnerAttention(null), undefined);
  assert.equal(runnerAttention(makeGoal({ dismissed: true })), undefined);
  assert.equal(runnerAttention(makeGoal()), undefined);
  assert.equal(runnerAttention(makeLoop()), undefined);
  assert.equal(runnerAttention(makeGoal({ phase: 'paused', reason: 'human' })), undefined);
  assert.deepEqual(runnerAttention(makeGoal({ phase: 'waiting', reason: 'approval' })), { kind: 'goal', details: 'Goal: Needs your answer' });
  assert.deepEqual(runnerAttention(makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'check_in' })), { kind: 'goal', details: 'Goal: Keep going?' });
  assert.deepEqual(runnerAttention(makeLoop({ phase: 'paused', reason: 'limit', limitKind: 'check_in' })), { kind: 'loop', details: 'Loop: Keep it going?' });
  assert.deepEqual(runnerAttention(makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'cost' })), { kind: 'goal', details: 'Goal: Out of budget. Keep going?' });
  // A run that is over never asks, even if the reason it once stopped for is still on it.
  for (const phase of ['completed', 'ended', 'failed', 'stopped']) assert.equal(runnerAttention(makeLoop({ phase, reason: 'limit', limitKind: 'cost' })), undefined, phase);
});

test('applyIntervalUpdate sends update_interval only and returns ok on applied revision', async () => {
  const calls = [];
  const updated = makeLoop({ revision: 9, intervalSeconds: 90 });
  const backend = {
    roomRunnerAction: async (room, id, rev, _reqId, payload) => {
      calls.push({ room, id, rev, payload });
      return { applied: updated };
    },
  };

  const result = await applyIntervalUpdate(backend, 'room-1', makeLoop({ revision: 8 }), 90);
  assert.deepEqual(result, { ok: true, conflict: false, snapshot: updated });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].room, 'room-1');
  assert.equal(calls[0].id, 'loop-1');
  assert.equal(calls[0].rev, 8);
  assert.equal(calls[0].payload.action, 'update_interval');
  assert.equal(calls[0].payload.intervalSeconds, 90);
  assert.equal(calls[0].payload.limits, undefined);
});

test('applyIntervalUpdate handles stale-revision conflict without claiming success or resuming', async () => {
  const actions = [];
  const authoritative = makeLoop({ revision: 9, phase: 'paused', reason: 'human', intervalSeconds: 600 });
  const backend = {
    roomRunnerAction: async (_room, _id, _rev, _reqId, payload) => {
      actions.push(payload.action);
      return { conflict: authoritative };
    },
  };

  const staleSnapshot = makeLoop({ revision: 8, phase: 'paused', reason: 'limit', limitKind: 'check_in' });
  const result = await applyIntervalUpdate(backend, 'room-1', staleSnapshot, 900);

  assert.equal(result.ok, false);
  assert.equal(result.conflict, true);
  assert.equal(result.snapshot, authoritative);
  assert.deepEqual(actions, ['update_interval']);
});

test('applyIntervalUpdate does not auto-resume a check-in paused loop when applied', async () => {
  const actions = [];
  const applied = makeLoop({ revision: 9, phase: 'paused', reason: 'limit', limitKind: 'check_in', intervalSeconds: 1200 });
  const backend = {
    roomRunnerAction: async (_room, _id, _rev, _reqId, payload) => {
      actions.push(payload.action);
      return { applied };
    },
  };

  const result = await applyIntervalUpdate(
    backend,
    'room-1',
    makeLoop({ revision: 8, phase: 'paused', reason: 'limit', limitKind: 'check_in' }),
    1200,
  );
  assert.deepEqual(result, { ok: true, conflict: false, snapshot: applied });
  assert.deepEqual(actions, ['update_interval']);
});

test('applyIntervalUpdate rejects non-loop runners and out-of-range intervals before calling host', async () => {
  let called = 0;
  const backend = {
    roomRunnerAction: async () => {
      called++;
      return { applied: null };
    },
  };

  await assert.rejects(applyIntervalUpdate(backend, 'room-1', makeGoal(), 60), /Only loops/);
  await assert.rejects(applyIntervalUpdate(backend, 'room-1', makeLoop(), 9), /Invalid interval/);
  await assert.rejects(applyIntervalUpdate(backend, 'room-1', makeLoop(), 86_401), /Invalid interval/);
  await assert.rejects(applyIntervalUpdate(backend, 'room-1', makeLoop(), 60.5), /Invalid interval/);
  assert.equal(called, 0);
});
