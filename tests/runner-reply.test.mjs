import test from 'node:test';
import assert from 'node:assert/strict';
import { detectRunnerReply, replyStillFits } from '../src/runner/reply.ts';

const base = { schemaVersion: 1, id: 'run-1', roomId: 'r', revision: 4, generation: 1, reason: 'none', limitKind: null, workers: ['w1'], limits: { lifetimeMs: 7_200_000 }, usage: { turns: 3, invocations: 3 }, startedAt: 0, deadlineAt: 1e12 };
const goal = (over = {}) => ({ ...base, kind: 'goal', phase: 'running', objective: 'Fix the tests', ...over });
const loop = (over = {}) => ({ ...base, kind: 'loop', phase: 'scheduled', prompt: 'Check CI', intervalSeconds: 600, ...over });
const checkIn = { phase: 'paused', reason: 'limit', limitKind: 'check_in' };
const mine = { phase: 'paused', reason: 'human' };
const said = (text, run, context) => detectRunnerReply(text, run, context)?.action ?? null;
const each = (expected, run, context, lines) => { for (const line of lines) assert.equal(said(line, run, context), expected, JSON.stringify(line)); };

test('a paused run picks back up when told to, in the ways people say it', () => {
  for (const paused of [checkIn, mine, { phase: 'paused', reason: 'recovery' }, { phase: 'paused', reason: 'blocked' }]) {
    each('resume', goal(paused), {}, [
      'keep going', 'Keep going.', 'keep going!', 'Keep going 👍', 'ok keep going', 'Yes, keep going please', 'no, keep going', 'continue', 'Continue working on it',
      'resume', 'resume the goal', 'carry on', 'keep working on this', 'pick it back up', 'pick up where you left off', "don't stop", 'dont stop', 'can you keep going?', 'you can continue now',
      'keep going until all the tests pass', 'keep going, but skip the deploy', 'Continue and run the linter after each change', "keep working but don't touch the config file",
      'no keep going', 'keep going and let me know when you are done', 'continue, and tell me if it fails', 'keep going 👍🏽', 'carry on. The footer can wait until later.',
    ]);
  }
  each('resume', loop(mine), {}, ['keep checking', 'resume the loop', 'keep the loop going', 'keep it running']);
});

test('ordinary chat never changes a paused run', () => {
  each(null, goal(mine), { asked: true }, [
    'yes', 'ok', 'sure', 'go ahead', 'do it', 'no', 'stop', 'thanks', 'looks good', 'what is left?', 'keep going?', 'should we continue?', 'how do we keep going from here?',
    'continue tomorrow', 'keep going once CI is green', 'resume when I am back', 'continue, but only after I merge', 'continue, but not yet', 'keep going, when you have time', 'continue with the explanation', 'keep going on about it',
    'keep the old tests', 'I would keep going if I were you', 'the build should continue to pass', '', '   ', 'keep going\n\nhere is the log',
  ]);
  const blocked = { phase: 'paused', reason: 'blocked', checkpoint: { done: '', next: '', blocker: 'Which key should I use?', criteria: [] } };
  each(null, goal(blocked), { asked: true }, ['yes', 'no', 'sure', 'go ahead', 'use the staging key']);
});

test('Deck\'s own question takes a bare yes or no, and nothing else does', () => {
  each('resume', goal(checkIn), { asked: true }, ['yes', 'Yes please', 'yep', 'sure', 'ok', 'go ahead', 'yes, go for it', 'please do', '👍', 'sounds good']);
  each('resume', goal({ phase: 'paused', reason: 'blocked' }), { asked: true }, ['yes']);
  each('end', goal(checkIn), { asked: true }, ['no', 'nope', 'no thanks', 'stop', 'stop here', "that's enough", "we're done", 'call it a day', 'no, stop']);
  // Once the conversation has moved on, a bare yes is for whoever spoke last.
  each(null, goal(checkIn), { asked: false }, ['yes', 'ok', 'sure', 'no', 'go ahead', "that's enough"]);
  each('end', goal(checkIn), { asked: false }, ['stop', 'stop here', 'end it', 'wrap it up']);
  each(null, goal(checkIn), { asked: false, busy: true }, ['stop', 'end it']);
});

test('a working run pauses when told to stop, which can be undone', () => {
  each('pause', goal(), {}, [
    'pause', 'stop', 'Stop!', 'stop for now', 'pause the goal', 'pause this for a bit', 'hold on', 'wait', 'wait a sec', 'hang on a minute', 'please stop', 'can you pause?', 'stop here', 'stop working on this',
    "stop, you're breaking the config", 'pause for 10 minutes', 'stop until tomorrow', 'pause and summarize', 'halt',
  ]);
  each('pause', loop(), {}, ['pause', 'stop', 'stop the loop', 'stop checking', 'pause the loop for today']);
  each('pause', loop({ phase: 'running' }), { busy: true }, ['stop', 'wait']);
  each(null, goal(), {}, [
    'stop changing the config file', 'stop the server', 'stop asking me that', "don't pause", "don't stop", 'wait for CI before you merge', 'the tests pause for ten seconds', 'should I stop?', 'stop?',
    'pause the video on the landing page', 'stop using tabs', 'keep going', 'yes', 'no', 'hold the line',
  ]);
});

test('"stop" to an agent busy with something else is not about a loop that is only waiting for its next run', () => {
  each(null, loop(), { busy: true }, ['stop', 'pause', 'stop it']);
  each('pause', loop(), { busy: true }, ['stop the loop', 'pause the loop']);
  each(null, loop(), {}, ['wait', 'hold on', 'end it', 'wrap it up']);
});

test('ending needs its name, a wrap-up, or to be the thing that is running', () => {
  for (const phase of [{}, checkIn, mine, { phase: 'waiting', reason: 'approval' }]) {
    each('end', goal(phase), {}, ['end the goal', 'cancel this goal', "we're done with this goal", 'stop the goal for good', 'end the goal, it is good enough', 'Cancel the goal and start over']);
  }
  each('end', goal(), {}, ['stop here and summarize', 'Stop here and summarise what you have so far', 'stop and sum it up', 'end it and give me a summary', 'wrap it up', 'end it']);
  each('end', loop(), {}, ['end the loop', 'remove this loop', 'end the loop and tell me what you found']);
  each(null, goal(), {}, ['finish the goal', 'finish it', 'cancel it', 'cancel the deployment', 'kill the server', 'end the paragraph there', 'close the loop with the design team', 'drop the table', 'end this section with a summary']);
});

test('a run waiting on an approval is never approved, resumed or paused by chat', () => {
  const waiting = { phase: 'waiting', reason: 'approval', pendingRequestId: 'req-1' };
  each(null, goal(waiting), { asked: true }, ['yes', 'ok', 'approve', 'approved', 'keep going', 'continue', 'go ahead', 'pause', 'stop', 'no', 'stop here and summarize']);
  each(null, loop(waiting), { asked: true }, ['every 30 minutes', 'keep going']);
});

test('a loop takes a new schedule in plain words', () => {
  const every = (text, over) => detectRunnerReply(text, loop(over));
  for (const [text, seconds] of [
    ['every 30 minutes', 1800], ['Every 30 min instead', 1800], ['every 90s', 90], ['every 2 hours', 7200], ['every half hour', 1800], ['every hour', 3600], ['hourly', 3600], ['make it hourly', 3600],
    ['change it to every 5 minutes', 300], ['run it every hour from now on', 3600], ['can you check every hour instead?', 3600], ['slow it down to every 2h', 7200], ['once an hour', 3600], ['every day', 86400], ['daily', 86400],
    ['set the interval to 45 minutes', 2700], ['change the schedule to every twenty minutes', 1200], ['go back to every ten minutes', 600], ['check every hour, and only tell me when it is red', 3600],
  ]) {
    assert.deepEqual(every(text), { action: 'interval', seconds }, text);
    assert.deepEqual(every(text, mine), { action: 'interval', seconds }, `${text} while paused`);
  }
  for (const text of ['make it 5 minutes', 'every test should pass', 'every hour the backup runs', 'every hour, I think', 'check the CI every 5 minutes and email me', '30 minutes', 'every time it fails', 'it runs every hour']) assert.equal(every(text), null, text);
  each(null, goal(), {}, ['every 30 minutes', 'hourly', 'make it hourly']);
});

test('a schedule Deck cannot keep is refused out loud, never quietly changed to one it can', () => {
  for (const text of ['every 5 seconds', 'every 2 days', 'weekly', 'every week']) {
    const reply = detectRunnerReply(text, loop());
    assert.equal(reply?.action, 'none', text);
    assert.match(reply.problem, /10 seconds to every 24 hours\. This one still runs every 10 minutes\./);
  }
});

test('the agent is asked to answer only when the message is more than the instruction', () => {
  const more = (text, run, context) => { const reply = detectRunnerReply(text, run, context); return reply && [reply.action, !!reply.more]; };
  for (const [text, run, expected] of [
    ['pause', goal(), ['pause', false]], ['stop for now', goal(), ['pause', false]], ['end the goal', goal(), ['end', false]], ['stop here', goal(checkIn), ['end', false]], ['every 30 minutes', loop(), ['interval', false]],
    ['pause and summarize', goal(), ['pause', true]], ["stop, you're breaking the config", goal(), ['pause', true]],
    ['stop here and summarize', goal(checkIn), ['end', true]], ['end the goal, it is good enough', goal(), ['end', true]], ['cancel the goal and start over', goal(), ['end', true]],
    // A run that keeps going reads the rest on its next turn, so nobody else has to answer.
    ['keep going, but skip the deploy', goal(checkIn), ['resume', false]],
  ]) assert.deepEqual(more(text, run), expected, text);
});

test('chat cannot spend past a used-up limit', () => {
  for (const limitKind of ['cost', 'invocations', null]) {
    const spent = goal({ phase: 'paused', reason: 'limit', limitKind });
    for (const text of ['keep going', 'yes', 'continue']) {
      const reply = detectRunnerReply(text, spent, { asked: true });
      assert.equal(reply?.action, 'none', `${text} at ${limitKind}`);
      assert.match(reply.problem, /used up its limit/);
    }
    assert.equal(said('continue to explain why it stopped', spent), null, 'a request to the agent stays one');
    assert.equal(said('stop here and summarize', spent), 'end');
  }
  // Typing the button's own words does not press it, and says which button to press.
  const spent = goal({ phase: 'paused', reason: 'limit', limitKind: 'cost', limits: { lifetimeMs: 7_200_000, maxCostMicros: 5_000_000 } });
  for (const text of ['Keep going with another $5.00', 'keep going', 'continue with another 5 dollars']) assert.match(detectRunnerReply(text, spent)?.problem, /Press “Keep going with another \$5\.00”/, text);
});

test('a message to someone else, or about the other kind, is not for the run', () => {
  const who = { workers: ['claude', 'claude-2'] };
  each('resume', goal(mine), who, ['@claude keep going', 'claude, keep going', 'keep going claude', '@Claude, continue', '@all keep going', '@claude-2 keep going']);
  each(null, goal(mine), who, ['@codex keep going', '@claude @codex keep going']);
  each('pause', goal(), who, ['@claude stop']);
  each(null, goal(), who, ['@codex stop']);
  each(null, goal(), {}, ['end the loop', 'pause the loop', 'stop the loop']);
  each(null, loop(), {}, ['end the goal', 'pause the goal']);
});

test('a finished, dismissed or missing run takes no instructions', () => {
  for (const run of [null, goal({ phase: 'completed' }), goal({ phase: 'ended' }), goal({ ...mine, dismissed: true })]) each(null, run, { asked: true }, ['keep going', 'stop', 'end the goal', 'yes']);
});

test('an instruction is checked again when the run moved on first', () => {
  assert.equal(replyStillFits({ action: 'pause' }, goal()), true);
  assert.equal(replyStillFits({ action: 'pause' }, goal(mine)), false, 'already paused');
  assert.equal(replyStillFits({ action: 'pause' }, goal({ phase: 'waiting' })), false);
  assert.equal(replyStillFits({ action: 'resume' }, goal(mine)), true);
  assert.equal(replyStillFits({ action: 'resume' }, goal()), false, 'already going');
  assert.equal(replyStillFits({ action: 'resume' }, goal({ phase: 'paused', reason: 'limit', limitKind: 'cost' })), false);
  assert.equal(replyStillFits({ action: 'end' }, goal({ phase: 'completed' })), false);
  assert.equal(replyStillFits({ action: 'interval', seconds: 60 }, loop(mine)), true);
  assert.equal(replyStillFits({ action: 'none', problem: '' }, loop()), false);
});
