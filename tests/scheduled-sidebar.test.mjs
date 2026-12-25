// tests/scheduled-sidebar.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { formatCadence, loopStatus, loopTitle, scheduledLoops } from '../src/scheduledSidebar.ts';

const loop = (over = {}) => ({ schemaVersion: 1, id: 'r1', roomId: 'room', revision: 1, generation: 1, kind: 'loop', phase: 'scheduled', reason: 'none', prompt: 'Check CI', intervalSeconds: 600, workers: [], limits: { schemaVersion: 1, lifetimeMs: 60_000 }, usage: { turns: 0, invocations: 0, costMicros: null, unknownCostTurns: 0, elapsedMs: 0 }, startedAt: 0, deadlineAt: 0, ...over });
const titles = (map) => (room) => map[room];

test('cadence is written the way the panel writes it', () => {
  assert.equal(formatCadence(600), '10m');
  assert.equal(formatCadence(3600), '1h');
  assert.equal(formatCadence(7200), '2h');
  assert.equal(formatCadence(45), '45s');
  assert.equal(formatCadence(90), '90s');
});

test('a missing or nonsense cadence is blank, never NaN', () => {
  assert.equal(formatCadence(undefined), '');
  assert.equal(formatCadence(null), '');
  assert.equal(formatCadence(0), '');
  assert.equal(formatCadence(-5), '');
  assert.equal(formatCadence(Number.NaN), '');
  assert.equal(formatCadence(Number.POSITIVE_INFINITY), '');
});

test('only unfinished phases get a word', () => {
  assert.equal(loopStatus('waiting'), 'Waiting for you');
  assert.equal(loopStatus('running'), 'Running');
  assert.equal(loopStatus('scheduled'), 'Scheduled');
  assert.equal(loopStatus('paused'), 'Paused');
  assert.equal(loopStatus('completed'), null);
  assert.equal(loopStatus('ended'), null);
  assert.equal(loopStatus(undefined), null);
});

test('a long objective is cut for a rail row', () => {
  assert.equal(loopTitle({ prompt: '  Check   CI  ' }), 'Check CI');
  const long = 'x'.repeat(200);
  const cut = loopTitle({ prompt: long });
  assert.equal(cut.length, 120);
  assert.ok(cut.endsWith('…'));
  assert.equal(loopTitle({ objective: 'Ship it', prompt: 'ignored' }), 'Ship it');
});

test('only live loops with a known thread are listed, and goals never are', () => {
  const runners = {
    a: loop({ id: 'a' }),
    b: loop({ id: 'b', kind: 'goal', objective: 'Ship' }),
    c: loop({ id: 'c', phase: 'completed' }),
    d: loop({ id: 'd', phase: 'ended' }),
    e: loop({ id: 'e', dismissed: true }),
    f: loop({ id: 'f' }),
  };
  const rows = scheduledLoops(runners, titles({ a: 'CI health', f: 'Nightly' }));
  assert.deepEqual(rows.map((r) => r.roomId).sort(), ['a', 'f']);
});

test('needs-you first, then running, then the next check, then paused', () => {
  const runners = {
    paused: loop({ phase: 'paused' }),
    soon: loop({ phase: 'scheduled', nextRunAt: 100 }),
    later: loop({ phase: 'scheduled', nextRunAt: 900 }),
    running: loop({ phase: 'running' }),
    needs: loop({ phase: 'waiting' }),
  };
  const rows = scheduledLoops(runners, titles({ paused: 'p', soon: 's', later: 'l', running: 'r', needs: 'n' }));
  assert.deepEqual(rows.map((r) => r.status), ['Waiting for you', 'Running', 'Scheduled', 'Scheduled', 'Paused']);
  assert.deepEqual(rows.slice(2, 4).map((r) => r.roomId), ['soon', 'later']);
});

test('rows carry the thread title, cadence and status the rail draws', () => {
  const [row] = scheduledLoops({ a: loop({ id: 'x' }) }, titles({ a: 'CI health' }));
  assert.deepEqual({ title: row.title, cadence: row.cadence, status: row.status, runnerId: row.runnerId }, { title: 'CI health', cadence: '10m', status: 'Scheduled', runnerId: 'x' });
});

test('no map and no titles give an empty list, never a crash', () => {
  assert.deepEqual(scheduledLoops(null, () => 'x'), []);
  assert.deepEqual(scheduledLoops(undefined, () => 'x'), []);
  assert.deepEqual(scheduledLoops({ a: loop() }, () => undefined), []);
  assert.deepEqual(scheduledLoops({ a: loop() }, () => '   '), []);
});

test('paused loops needing attention rank as Waiting for you, ordinary pauses stay Paused', () => {
  assert.equal(loopStatus('paused', 'none'), 'Paused');
  assert.equal(loopStatus('paused', 'human'), 'Paused');
  assert.equal(loopStatus('paused', 'limit', 'check_in'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'limit', 'cost'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'limit', 'invocations'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'limit'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'blocked'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'stuck'), 'Waiting for you');
  assert.equal(loopStatus('paused', 'provider_error'), 'Waiting for you');
  for (const reason of ['provider_usage', 'configuration', 'storage', 'approval', 'question']) assert.equal(loopStatus('paused', reason), 'Waiting for you', reason);

  const runners = {
    human: loop({ phase: 'paused', reason: 'human' }),
    checkIn: loop({ phase: 'paused', reason: 'limit', limitKind: 'check_in' }),
    cost: loop({ phase: 'paused', reason: 'limit', limitKind: 'cost' }),
    running: loop({ phase: 'running' }),
  };
  const rows = scheduledLoops(runners, titles({ human: 'Human pause', checkIn: 'Check-in', cost: 'Cost cap', running: 'Running' }));
  assert.deepEqual(rows.map((r) => [r.roomId, r.status, r.rank]), [
    ['checkIn', 'Waiting for you', 3],
    ['cost', 'Waiting for you', 3],
    ['running', 'Running', 2],
    ['human', 'Paused', 0],
  ]);
});
