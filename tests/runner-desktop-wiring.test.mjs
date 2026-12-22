import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  applyIntervalUpdate,
  runnerHeaderPill,
  runnerPanelMeta,
  shouldAutoResumeOnChat,
} from '../src/runner/desktopHost.ts';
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

test('runnerHeaderPill renders quiet active pills for goals and loops without fake counts', () => {
  const activeGoal = runnerHeaderPill(makeGoal(), 0, 31_000);
  assert.deepEqual(activeGoal, { label: 'Goal · Working', attention: false, tone: 'active' });

  const goalWithChecklist = runnerHeaderPill(
    makeGoal({
      checkpoint: {
        done: 'Step 1',
        next: 'Step 2',
        blocker: null,
        criteria: [
          { id: 'c1', status: 'done', evidence: [] },
          { id: 'c2', status: 'pending', evidence: [] },
          { id: 'c3', status: 'pending', evidence: [] },
        ],
      },
    }),
    0,
    31_000,
  );
  assert.deepEqual(goalWithChecklist, { label: 'Goal · 1/3', attention: false, tone: 'active' });

  const activeLoop = runnerHeaderPill(makeLoop({ intervalSeconds: 600 }), 0, 31_000);
  assert.deepEqual(activeLoop, { label: 'Loop · 10m', attention: false, tone: 'active' });

  const exactLoop = runnerHeaderPill(makeLoop({ phase: 'running', intervalSeconds: 90 }), 0, 31_000);
  assert.deepEqual(exactLoop, { label: 'Loop · 90s', attention: false, tone: 'active' });
});

test('runnerHeaderPill distinguishes human pause, waiting approval, soft check-in, and hard caps', () => {
  const humanPausedGoal = runnerHeaderPill(makeGoal({ phase: 'paused', reason: 'human' }), 0, 31_000);
  assert.deepEqual(humanPausedGoal, { label: 'Goal · Paused', attention: false, tone: 'paused' });

  const humanPausedLoop = runnerHeaderPill(makeLoop({ phase: 'paused', reason: 'human' }), 0, 31_000);
  assert.deepEqual(humanPausedLoop, { label: 'Loop · Paused', attention: false, tone: 'paused' });

  const waitingGoal = runnerHeaderPill(
    makeGoal({ phase: 'waiting', reason: 'approval', pendingRequestId: 'req-1' }),
    0,
    31_000,
  );
  assert.deepEqual(waitingGoal, { label: 'Goal · Waiting for you', attention: true, tone: 'waiting' });

  const softCheckIn = runnerHeaderPill(
    makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'check_in' }),
    0,
    31_000,
  );
  assert.deepEqual(softCheckIn, { label: 'Goal · Waiting for you', attention: true, tone: 'attention' });

  const loopCheckIn = runnerHeaderPill(
    makeLoop({ phase: 'paused', reason: 'limit', limitKind: 'check_in' }),
    0,
    31_000,
  );
  assert.deepEqual(loopCheckIn, { label: 'Loop · Waiting for you', attention: true, tone: 'attention' });

  const costCap = runnerHeaderPill(
    makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'cost' }),
    0,
    31_000,
  );
  assert.deepEqual(costCap, { label: 'Goal · Limit hit', attention: true, tone: 'attention' });

  const callCap = runnerHeaderPill(
    makeLoop({ phase: 'paused', reason: 'limit', limitKind: 'invocations' }),
    0,
    31_000,
  );
  assert.deepEqual(callCap, { label: 'Loop · Limit hit', attention: true, tone: 'attention' });

  const unknownHardCap = runnerHeaderPill(
    makeGoal({ phase: 'paused', reason: 'limit', limitKind: null }),
    0,
    31_000,
  );
  assert.deepEqual(unknownHardCap, { label: 'Goal · Limit hit', attention: true, tone: 'attention' });
});

test('runnerPanelMeta maps RightPanel tab label and attention flag across states', () => {
  assert.equal(runnerPanelMeta(null), undefined);
  assert.equal(runnerPanelMeta(makeGoal({ dismissed: true })), undefined);

  assert.deepEqual(runnerPanelMeta(makeGoal()), { tabLabel: 'Goal', attention: false });
  assert.deepEqual(runnerPanelMeta(makeLoop()), { tabLabel: 'Loop', attention: false });
  assert.deepEqual(runnerPanelMeta(makeGoal({ phase: 'paused', reason: 'human' })), {
    tabLabel: 'Goal',
    attention: false,
  });

  const waiting = runnerPanelMeta(makeGoal({ phase: 'waiting', reason: 'approval' }));
  assert.equal(waiting?.tabLabel, 'Goal');
  assert.equal(waiting?.attention, true);
  assert.match(waiting?.details ?? '', /waiting/i);

  const checkIn = runnerPanelMeta(makeLoop({ phase: 'paused', reason: 'limit', limitKind: 'check_in' }));
  assert.equal(checkIn?.tabLabel, 'Loop');
  assert.equal(checkIn?.attention, true);
  assert.match(checkIn?.details ?? '', /check-in/i);

  const hardLimit = runnerPanelMeta(makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'cost' }));
  assert.equal(hardLimit?.tabLabel, 'Goal');
  assert.equal(hardLimit?.attention, true);
  assert.match(hardLimit?.details ?? '', /cost cap/i);

  // Terminal runs keep their tab label while open for review, but never trigger amber attention
  // even if a stale limit/error reason remained on the snapshot.
  for (const phase of ['completed', 'ended', 'failed', 'stopped']) {
    assert.deepEqual(
      runnerPanelMeta(makeLoop({ phase, reason: 'limit', limitKind: 'cost' })),
      { tabLabel: 'Loop', attention: false },
      `terminal phase ${phase} must not flag attention`,
    );
  }
});

test('shouldAutoResumeOnChat always returns false as a non-resuming guardrail', () => {
  assert.equal(shouldAutoResumeOnChat(), false);
  assert.equal(shouldAutoResumeOnChat(null), false);
  assert.equal(shouldAutoResumeOnChat(makeGoal({ phase: 'paused', reason: 'human' })), false);
  assert.equal(shouldAutoResumeOnChat(makeGoal({ phase: 'paused', reason: 'limit', limitKind: 'check_in' })), false);
  assert.equal(shouldAutoResumeOnChat(makeGoal({ phase: 'waiting', reason: 'approval', pendingRequestId: 'req-1' })), false);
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
