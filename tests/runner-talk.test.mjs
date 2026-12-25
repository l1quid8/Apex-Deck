import test from 'node:test';
import assert from 'node:assert/strict';
import { runnerAsk } from '../src/runner/ask.ts';
import { runnerAnswerTalk, runnerTalk, runThreadName } from '../src/runner/talk.ts';
import { defaultLimitsForKind } from '../src/runner/types.ts';

const claude = { id: 'claude', display_name: 'Claude' }, codex = { id: 'codex', display_name: 'Codex' };
const run = (over = {}) => ({
  schemaVersion: 1, id: 'run-1', roomId: 'room-1', revision: 4, generation: 1, kind: 'goal', phase: 'running', reason: 'none', limitKind: null,
  objective: 'Fix the checkout tests', workers: ['claude'], checker: null, checkpoint: null, limits: defaultLimitsForKind(over.kind ?? 'goal'),
  usage: { turns: 3, invocations: 3, costMicros: null, unknownCostTurns: 0, elapsedMs: 60_000 }, startedAt: 1, deadlineAt: 2, ...over,
});
const checkIn = (over = {}) => run({ phase: 'paused', reason: 'limit', limitKind: 'check_in', ...over });
/**
 * One run, kept the way the real host keeps it: a stale revision is a conflict, a used-up limit can't
 * be resumed, and a message arriving while the run is on moves it along. `moved` is what the run
 * turned into by the time of each action, or an error the machine gives instead.
 */
const host = (state, moved = []) => {
  const calls = [];
  let now = state;
  const usedUp = ({ limits, usage }) => (limits.maxCostMicros && usage.costMicros >= limits.maxCostMicros ? 'cost' : limits.maxInvocations && usage.invocations >= limits.maxInvocations ? 'invocations' : null);
  return {
    calls,
    hears() { if (!['paused', 'completed', 'ended'].includes(now.phase)) now = { ...now, revision: now.revision + 1, generation: now.generation + 1 }; },
    roomRunnerAction: async (room, id, revision, _request, { action, limits, intervalSeconds }) => {
      calls.push({ room, id, revision, action, ...(limits && { limits }), ...(intervalSeconds && { intervalSeconds }) });
      const next = moved.shift();
      if (next instanceof Error) throw next;
      if (next) now = next;
      if (revision !== now.revision) return { conflict: now };
      if (action === 'resume' && usedUp(now)) throw Error('Raise the call cap before resuming');
      const change = { pause: { phase: 'paused', reason: 'human' }, resume: { phase: 'running', reason: 'none', limitKind: null }, end: { phase: 'ended' }, update_interval: { intervalSeconds } }[action]
        ?? { limits, limitKind: usedUp({ ...now, limits }), reason: usedUp({ ...now, limits }) ? 'limit' : 'human' };
      now = { ...now, ...change, revision: now.revision + 1 };
      return { applied: now };
    },
  };
};
/** Said right after one of Deck's own notes about the run, unless `last` says otherwise. */
const note = { seq: 9, speaker: { kind: 'bot', id: 'apex-agent' }, text: 'Goal started: Fix the checkout tests' };
const talk = (backend, state, text, over = {}) => runnerTalk(backend, 'room-1', state, text, { people: [claude], last: note, ...over });

test('ordinary chat is only chat', () => {
  assert.equal(talk(host(run()), run(), 'What did you change in the retry code?'), null);
});

test('stopping acts before the words are posted, and nobody is asked to answer them', async () => {
  const backend = host(run());
  const said = talk(backend, run(), 'pause for now');
  assert.equal(said.first, true, 'the words would wait behind the work they stop');
  assert.deepEqual(said.to, []);
  assert.deepEqual(backend.calls, [], 'nothing happens until it is carried out');
  const { snapshot, notice } = await said.act();
  assert.equal(snapshot.phase, 'paused');
  assert.equal(notice, undefined);
  assert.deepEqual(backend.calls, [{ room: 'room-1', id: 'run-1', revision: 4, action: 'pause' }]);
});

test('a paused run hears the words first, then picks back up', async () => {
  const backend = host(checkIn());
  const said = talk(backend, checkIn(), 'Keep going, but leave the config alone');
  assert.equal(said.first, false);
  assert.deepEqual(said.to, [], 'the run reads the rest on its next turn');
  assert.equal((await said.act()).snapshot.phase, 'running');
});

test('asking for a summary goes to the agent whose run it is', () => {
  const state = checkIn(), text = 'stop here and summarize';
  assert.deepEqual(talk(host(state), state, text, { people: [codex, claude] }).to, ['claude']);
  assert.equal(talk(host(state), state, text).to, null, 'a thread of one needs no choosing');
  assert.equal(talk(host(state), state, text, { people: [codex] }).to, null, 'nor does one it has left');
  assert.equal(talk(host(state), state, '@claude stop here and summarize', { people: [codex, claude] }).to, null, 'a name in the words already chooses');
});

const checkCi = (over = {}) => run({ kind: 'loop', phase: 'scheduled', objective: undefined, prompt: 'Check CI', intervalSeconds: 600, ...over });

test('a new schedule follows the words, which themselves move the loop along', async () => {
  const loop = checkCi(), backend = host(loop);
  const said = talk(backend, loop, 'every 30 minutes instead');
  assert.equal(said.first, false);
  backend.hears();
  assert.deepEqual(await said.act(), { snapshot: { ...loop, revision: 6, generation: 2, intervalSeconds: 1800 }, notice: 'This loop now runs every 30 minutes.' });
  assert.deepEqual(backend.calls.map((call) => [call.action, call.revision]), [['update_interval', 4], ['update_interval', 5]]);
});

test('a paused loop takes a new schedule, stays paused, and does not claim to be running', async () => {
  const loop = checkCi({ phase: 'paused', reason: 'human' }), backend = host(loop);
  const { snapshot, notice } = await talk(backend, loop, 'every 30 minutes instead').act();
  assert.deepEqual([snapshot.phase, snapshot.intervalSeconds, notice], ['paused', 1800, "Once it's going again, this loop will run every 30 minutes."]);
  assert.deepEqual(backend.calls.map((call) => call.action), ['update_interval'], 'and never resumes by itself');
});

test('a pause that names its end is told it has none', async () => {
  assert.equal((await talk(host(run()), run(), 'pause until 5pm').act()).notice, 'This goal stays paused until you say “keep going”.');
});

test('an answer to the agent\'s own question is left for the agent', () => {
  const asks = (text) => ({ seq: 11, speaker: { kind: 'bot', id: 'claude' }, text });
  for (const text of ['yes', 'no', 'cancel', 'wrap it up']) assert.equal(talk(host(checkIn()), checkIn(), text, { last: asks('Two tests are left. Want me to skip the flaky one?') }), null, text);
  assert.equal(talk(host(checkCi()), checkCi(), 'every 30 seconds', { last: asks('How often should the widget refresh?') }), null);
  assert.ok(talk(host(checkIn()), checkIn(), 'yes', { last: asks('Two tests are left: login and export.') }), 'one that asks nothing leaves the question on screen');
});

test('what a loop cannot do is said, not sent', async () => {
  const loop = checkCi();
  const backend = host(loop);
  const said = talk(backend, loop, 'run every 2 days');
  assert.deepEqual(said.to, []);
  assert.match((await said.act()).notice, /every 10 seconds to every 24 hours/);
  assert.deepEqual(backend.calls, []);
});

test('a run that moved on is asked again while the words still fit, and told apart from one that ended', async () => {
  const next = run({ revision: 5 }), over = run({ revision: 6, phase: 'completed' });
  const again = host(run(), [next]);
  assert.equal((await talk(again, run(), 'pause').act()).snapshot.phase, 'paused');
  assert.deepEqual(again.calls.map((call) => call.revision), [4, 5]);
  const late = host(run(), [over]);
  assert.deepEqual(await talk(late, run(), 'pause').act(), { snapshot: over, notice: 'This goal had already moved on, so nothing changed.' });
  assert.equal(late.calls.length, 1);
});

test('a machine that refuses says what could not be done', async () => {
  const outcome = await talk(host(run(), [Error('Host is offline')]), run(), 'end the goal').act();
  assert.deepEqual(outcome, { notice: "Couldn't end this goal: Host is offline", failed: true });
});

test('answer buttons are said first, and only a stop asks for an answer', async () => {
  const state = checkIn(), people = [codex, claude];
  const keep = runnerAnswerTalk(host(state), 'room-1', state, { text: 'Keep going', action: 'resume' }, people);
  assert.deepEqual([keep.to, keep.first], [[], false]);
  const stop = runnerAnswerTalk(host(state), 'room-1', state, { text: 'Stop here and summarize', action: 'end' }, people);
  assert.deepEqual([stop.to, stop.first], [['claude'], false]);
  assert.equal((await stop.act()).snapshot.phase, 'ended');
});

test('adding to a budget raises it once and then resumes, and a conflict spends nothing', async () => {
  const spent = run({ phase: 'paused', reason: 'limit', limitKind: 'cost', limits: { ...defaultLimitsForKind('goal'), maxCostMicros: 5_000_000 } });
  const add = { text: 'Keep going with another $5.00', action: 'add' };
  const backend = host(spent);
  assert.equal((await runnerAnswerTalk(backend, 'room-1', spent, add, [claude]).act()).snapshot.phase, 'running');
  assert.deepEqual(backend.calls.map((call) => [call.action, call.limits?.maxCostMicros]), [['update_limits', 10_000_000], ['resume', undefined]]);
  const raced = host(spent, [{ ...spent, revision: 9 }]);
  assert.match((await runnerAnswerTalk(raced, 'room-1', spent, add, [claude]).act()).notice, /nothing changed/);
  assert.deepEqual(raced.calls.map((call) => call.action), ['update_limits'], 'never tried again without asking');
});

test('a second limit that is also used up is asked about next, not run into', async () => {
  const spent = run({ phase: 'paused', reason: 'limit', limitKind: 'cost', limits: { ...defaultLimitsForKind('goal'), maxCostMicros: 5_000_000, maxInvocations: 120 }, usage: { ...run().usage, costMicros: 5_000_000, invocations: 120 } });
  const backend = host(spent);
  const { snapshot, notice, failed } = await runnerAnswerTalk(backend, 'room-1', spent, { text: 'Keep going with another $5.00', action: 'add' }, [claude]).act();
  assert.deepEqual(backend.calls.map((call) => call.action), ['update_limits']);
  assert.deepEqual([notice, failed], [undefined, undefined]);
  assert.equal(runnerAsk(snapshot).question, 'Should I keep going with another 120 calls?');
});

test('a thread a goal starts is named after the goal, unless it has a name', () => {
  assert.equal(runThreadName('Group chat', 'Fix the checkout tests'), 'Fix the checkout tests');
  assert.equal(runThreadName('New thread', '  Fix the\tcheckout tests\nand leave the config'), 'Fix the checkout tests');
  const long = runThreadName('', 'Keep working on the checkout failures until every one of the tests passes');
  assert.equal(long, 'Keep working on the checkout failures until…');
  assert.ok(long.length <= 49);
  assert.equal(runThreadName('Checkout', 'Fix the checkout tests'), null);
  assert.equal(runThreadName('Group chat', '  '), null);
});
