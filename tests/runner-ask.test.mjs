import test from 'node:test';
import assert from 'node:assert/strict';
import { moreRoom, runnerAsk, spokenEvery, spokenTime } from '../src/runner/ask.ts';
import { applyRunnerAnswer, applyRunnerReply } from '../src/runner/client.ts';
import { runnerView } from '../src/runner/viewModel.ts';

const HOUR = 3_600_000;
const base = {
  schemaVersion: 1, id: 'run-1', roomId: 'r', revision: 4, generation: 1, kind: 'goal', phase: 'paused', reason: 'limit', limitKind: 'check_in',
  objective: 'Fix the checkout tests', workers: ['w1'], checkpoint: null, startedAt: 0, deadlineAt: 1e12,
  limits: { schemaVersion: 1, maxTurns: 30, maxInvocations: 120, lifetimeMs: 2 * HOUR, maxCostMicros: 5_000_000 },
  usage: { turns: 30, invocations: 34, costMicros: 1_200_000, unknownCostTurns: 0, elapsedMs: 2 * HOUR + 4 * 60_000 },
};
const run = (over = {}) => ({ ...base, ...over });
const steps = [{ id: 'Reproduce it', status: 'done', evidence: [] }, { id: 'Patch it', status: 'done', evidence: [] }, { id: 'Deploy it', status: 'pending', evidence: [] }];
const checkpoint = (over = {}) => ({ done: '', next: '', blocker: null, criteria: [], ...over });

test('a check-in is asked the way an agent would, with what is done and what is next', () => {
  const ask = runnerAsk(run({ checkpoint: checkpoint({ criteria: steps, next: 'deploy to staging' }) }));
  assert.equal(ask.state, 'Checking in');
  assert.equal(ask.said, "I've been on this for 2 hours, 30 turns in, and it isn't finished yet. 2 of 3 steps are done. Next up: deploy to staging.");
  assert.equal(ask.question, 'Should I keep going?');
  assert.deepEqual(ask.answers, [{ text: 'Keep going', action: 'resume' }, { text: 'Stop here and summarize', action: 'end' }]);
  const loop = runnerAsk(run({ kind: 'loop', objective: undefined, prompt: 'Check CI', usage: { ...base.usage, turns: 1008, elapsedMs: 7 * 24 * HOUR } }));
  assert.equal(loop.said, 'This has been running for 7 days, 1,008 runs so far.');
  assert.equal(loop.question, 'Should I keep it going?');
});

test('nothing is asked while it works, waits on a request, is over, or was paused by you', () => {
  for (const over of [{ phase: 'running', reason: 'none', limitKind: null }, { phase: 'scheduled', reason: 'none', limitKind: null }, { phase: 'waiting', reason: 'approval', limitKind: null },
    { reason: 'human', limitKind: null }, { phase: 'completed' }, { phase: 'ended' }, { dismissed: true }]) assert.equal(runnerAsk(run(over)), null, JSON.stringify(over));
  assert.equal(runnerAsk(null), null);
});

test('every way a run stops by itself gets a question and at least one answer', () => {
  for (const reason of ['stuck', 'blocked', 'limit', 'provider_usage', 'provider_error', 'recovery', 'configuration', 'storage', 'approval', 'question']) {
    const ask = runnerAsk(run({ reason, limitKind: null }));
    for (const part of [ask.state, ask.short, ask.said, ask.question]) assert.ok(part.trim(), `${reason} says something`);
    assert.ok(ask.answers.length > 0, `${reason} can be answered`);
    assert.ok(ask.state.length <= 20, `${reason} fits the header`);
    assert.doesNotMatch(`${ask.said} ${ask.question}`, /runner|undefined|NaN|\[|_/i, `${reason} reads as plain words`);
  }
});

test('a provider\'s raw error never reaches the question', () => {
  for (const reason of ['provider_error', 'provider_usage']) {
    const ask = runnerAsk(run({ reason, limitKind: null, checkpoint: checkpoint({ blocker: 'HTTP 500 {"trace":"abc123"}' }) }));
    assert.doesNotMatch(JSON.stringify(ask), /abc123|HTTP 500/);
  }
});

test('a blocked run says what is in the way; one that only lacks proof asks to go on', () => {
  const blocked = runnerAsk(run({ reason: 'blocked', limitKind: null, checkpoint: checkpoint({ blocker: 'I need the staging key' }) }));
  assert.equal(blocked.state, 'Blocked');
  assert.match(blocked.said, /I need the staging key\./);
  assert.match(blocked.question, /Tell me here, then say “keep going”/);
  assert.equal(runnerAsk(run({ reason: 'blocked', limitKind: null })).state, 'Checking in');
});

test('a used-up limit names the amount one more helping costs, and only that button spends it', () => {
  const spent = run({ limitKind: 'cost', usage: { ...base.usage, costMicros: 5_310_000 } });
  assert.deepEqual(moreRoom(spent), { limits: { ...base.limits, maxCostMicros: 10_310_000 }, amount: '$5.00' }, 'a full helping, counted from what was really spent');
  const ask = runnerAsk(spent);
  assert.equal(ask.state, 'Out of budget');
  assert.deepEqual(ask.answers.map((a) => a.action), ['add', 'end']);
  assert.equal(ask.answers[0].text, 'Keep going with another $5.00');
  assert.equal(runnerAsk(run({ limitKind: 'invocations' })).answers[0].text, 'Keep going with another 120 calls');
  // At the top of what the host allows there is nothing left to offer.
  const topped = run({ limitKind: 'invocations', limits: { ...base.limits, maxInvocations: 1000 }, usage: { ...base.usage, invocations: 1000 } });
  assert.equal(moreRoom(topped), null);
  assert.deepEqual(runnerAsk(topped).answers.map((a) => a.action), ['end']);
  assert.equal(moreRoom(run()), null, 'a check-in needs no more of anything');
});

test('time is said, not counted', () => {
  for (const [ms, words] of [[10_000, 'less than a minute'], [60_000, 'a minute'], [5 * 60_000, '5 minutes'], [62 * 60_000, 'an hour'], [124 * 60_000, '2 hours'], [30 * HOUR, '30 hours'], [7 * 24 * HOUR, '7 days']]) assert.equal(spokenTime(ms), words);
});

test('the header flags every run that is waiting for you, and none that is not', () => {
  for (const reason of ['stuck', 'blocked', 'limit', 'provider_usage', 'provider_error', 'configuration', 'storage', 'approval', 'question']) assert.equal(runnerView(run({ reason, limitKind: null }), 0).needsYou, true, reason);
  for (const over of [{ reason: 'human', limitKind: null }, { reason: 'recovery', limitKind: null }, { phase: 'running', reason: 'none', limitKind: null }]) assert.equal(runnerView(run(over), 0).needsYou, false);
});

// ---- what the answers do -----------------------------------------------------------------------
const host = (...results) => {
  const calls = [];
  return { calls, roomRunnerAction: async (_room, id, revision, _request, payload) => { calls.push({ id, revision, ...payload }); return results.shift(); } };
};
const going = (revision) => ({ applied: run({ phase: 'running', reason: 'none', limitKind: null, revision }) });

test('words are asked again when the run moved on first, but only while they still fit it', async () => {
  const moved = host({ conflict: run({ revision: 5 }) }, going(6));
  const result = await applyRunnerReply(moved, 'r', run(), { action: 'resume' });
  assert.equal(result.done, true);
  assert.equal(result.snapshot.revision, 6);
  assert.deepEqual(moved.calls.map((c) => [c.action, c.revision]), [['resume', 4], ['resume', 5]]);

  const resumedElsewhere = host({ conflict: run({ phase: 'running', reason: 'none', limitKind: null, revision: 5 }) });
  assert.deepEqual((await applyRunnerReply(resumedElsewhere, 'r', run(), { action: 'resume' })).done, false);
  assert.equal(resumedElsewhere.calls.length, 1);

  const another = host({ conflict: run({ id: 'run-2', revision: 1 }) });
  const other = await applyRunnerReply(another, 'r', run(), { action: 'end' });
  assert.equal(other.done, false, 'a different run is never touched');
  assert.equal(other.snapshot.id, 'run-2');
  assert.equal(another.calls.length, 1);

  const busy = host(...Array.from({ length: 9 }, (_, i) => ({ conflict: run({ revision: 5 + i }) })));
  assert.equal((await applyRunnerReply(busy, 'r', run(), { action: 'end' })).done, false);
  assert.equal(busy.calls.length, 4, 'it gives up rather than fight over it');
});

test('a new schedule goes through as one, and never resumes a pause', async () => {
  const loop = run({ kind: 'loop', objective: undefined, prompt: 'Check CI', intervalSeconds: 600, reason: 'human', limitKind: null });
  const backend = host({ applied: { ...loop, revision: 5, intervalSeconds: 1800 } });
  await applyRunnerReply(backend, 'r', loop, { action: 'interval', seconds: 1800 });
  assert.deepEqual(backend.calls, [{ id: 'run-1', revision: 4, action: 'update_interval', limits: undefined, intervalSeconds: 1800 }]);
});

test('adding to a limit raises it once and then resumes; a conflict spends nothing', async () => {
  const spent = run({ limitKind: 'cost', usage: { ...base.usage, costMicros: 5_000_000 } });
  const backend = host({ applied: { ...spent, reason: 'human', limitKind: null, revision: 5, limits: { ...base.limits, maxCostMicros: 10_000_000 } } }, going(6));
  assert.equal((await applyRunnerAnswer(backend, 'r', spent, 'add')).done, true);
  assert.deepEqual(backend.calls.map((c) => [c.action, c.revision, c.limits?.maxCostMicros]), [['update_limits', 4, 10_000_000], ['resume', 5, undefined]]);

  const raced = host({ conflict: { ...spent, revision: 9 } });
  const lost = await applyRunnerAnswer(raced, 'r', spent, 'add');
  assert.equal(lost.done, false);
  assert.equal(lost.snapshot.revision, 9);
  assert.equal(raced.calls.length, 1, 'never retried');
  await assert.rejects(applyRunnerAnswer(host(), 'r', run(), 'add'), /can't be given any more/);
});
