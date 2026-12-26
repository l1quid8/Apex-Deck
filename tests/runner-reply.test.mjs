import test from 'node:test';
import assert from 'node:assert/strict';
import { detectRunnerReply, replyStillFits } from '../src/runner/reply.ts';

const base = { schemaVersion: 1, id: 'run-1', roomId: 'r', revision: 4, generation: 1, reason: 'none', limitKind: null, workers: ['w1'], limits: { lifetimeMs: 7_200_000 }, usage: { turns: 3, invocations: 3 }, startedAt: 0, deadlineAt: 1e12 };
const goal = (over = {}) => ({ ...base, kind: 'goal', phase: 'running', objective: 'Fix the tests', ...over });
const loop = (over = {}) => ({ ...base, kind: 'loop', phase: 'scheduled', prompt: 'Check CI', intervalSeconds: 600, ...over });
const checkIn = { phase: 'paused', reason: 'limit', limitKind: 'check_in' };
const mine = { phase: 'paused', reason: 'human' };
/** Nothing but the run to answer; an agent has said something since; or it asked something of its own. */
const nothing = { since: 'nothing' }, something = { since: 'something' }, question = { since: 'a question' };

/** 'pause', 'pause+' when the agent is to answer the rest, a number of seconds for a schedule, or null for ordinary chat. */
const read = (text, run, context) => { const reply = detectRunnerReply(text, run, context); return reply && (reply.seconds ?? reply.action + (reply.more ? '+' : '')); };
const each = (expected, run, context, lines) => { for (const line of lines) assert.equal(read(line, run, context), expected, JSON.stringify(line)); };

test('an instruction put off or left for later approval changes nothing, however it is joined', () => {
  each(null, goal(), nothing, [
    "end the goal, but let's not do that yet", "end the goal. Let's not do it yet", "end the goal. We shouldn't do that yet", 'end the goal, though not just yet',
    "end the goal, I haven't decided yet", 'end the goal, as long as I approve', 'end the goal, pending my ok',
  ]);
  each(null, loop(), nothing, [
    'change it to every hour, assuming I approve', 'change it to every hour, as long as I approve', 'change it to every hour, pending my ok', 'change it to every hour, given my approval',
    "change it to every hour. Let's not do that yet",
  ]);
  each(null, goal(mine), nothing, ["keep going, but let's not do that yet", "keep going, but let's not start until CI is green", "keep going, but let's not resume it for now", "keep going, but let's not continue"]);
  // More work for the run is not a change of mind.
  each('end+', goal(), nothing, ["end the goal and let's not forget the changelog"]);
  each(3600, loop(), nothing, ['change it to every hour, and skip weekends']);
  each('resume', goal(mine), nothing, ["keep going, and let's not change the header", "keep going, and let's not start a new branch", "keep going, and let's not continue with the old layout", "keep going, and let's not switch this file to tabs"]);
});

test('a paused run picks back up when told to, in the ways people say it', () => {
  for (const paused of [checkIn, mine, { phase: 'paused', reason: 'recovery' }, { phase: 'paused', reason: 'blocked' }]) {
    each('resume', goal(paused), nothing, [
      'keep going', 'Keep going.', 'keep going!', 'Keep going 👍', 'ok keep going', 'Yes, keep going please', 'no, keep going', 'no keep going', 'continue', 'Continue working on it', 'let\'s continue', 'feel free to continue',
      'resume', 'resume the goal', 'carry on', 'keep working on this', 'pick it back up', 'pick up where you left off', 'continue where you left off', "don't stop", 'dont stop', 'can you keep going?', 'you can continue now', '“keep going”',
      'keep going until all the tests pass', 'keep going for another hour', 'keep going, but skip the deploy', 'Continue and run the linter after each change', "keep working but don't touch the config file",
      'keep going and let me know when you are done', 'continue, and tell me if it fails', 'carry on. The footer can wait until later.', "Keep going. When you're done, tell me.", 'Keep going. Did you see the failing test? Skip it.',
      'Continue. Skip the footer for now.', 'keep going with the staging key', 'keep going\n\nHere is the key you asked about.', 'resume, but skip the footer',
    ]);
  }
  each('resume', loop(mine), nothing, ['keep checking', 'resume the loop', 'keep the loop going', 'keep it running', 'start the loop again']);
});

test('ordinary chat never changes a paused run', () => {
  each(null, goal(mine), nothing, [
    'yes', 'ok', 'sure', 'go ahead', 'do it', 'no', 'stop', 'try again', 'wrap it up', 'stop here and summarize', 'thanks', 'looks good', 'what is left?', 'keep going?', 'should we continue?', 'how do we keep going from here?',
    'continue tomorrow', 'continue in an hour', 'keep going once CI is green', 'resume when I am back', 'resume at 9am', 'continue, but only after I merge', 'continue, but not yet', 'keep going, when you have time', 'keep going. Actually, wait',
    'continue with the explanation', 'continue with part 2', 'continue the list', 'keep going on about it', 'keep the old tests', 'I would keep going if I were you', 'the build should continue to pass', '', '   ',
    'Resume, cover letter and portfolio pages all look off', 'resume and cover letter need a new layout', 'resume section looks great',
  ]);
  const blocked = { phase: 'paused', reason: 'blocked', checkpoint: { done: '', next: '', blocker: 'Which key should I use?', criteria: [] } };
  each(null, goal(blocked), nothing, ['yes', 'no', 'stop', 'sure', 'go ahead', 'use the staging key']);
  each('resume', goal(blocked), nothing, ['keep going, use the staging key']);
});

test('the question on screen takes a yes or a no, with or without more words', () => {
  each('resume', goal(checkIn), nothing, [
    'yes', 'Yes please', 'yes, please do', 'yep', 'yea', 'sure', 'ok', 'go ahead', 'yes, go for it', 'please do', '👍', 'sounds good', 'a bit longer', 'one more hour',
    'yes, but skip the deploy', 'yes skip the footer', 'yeah, use the staging key', "sure, but don't touch the config", 'yes, wait for CI before you merge', "yes, that's right", "yes, let me know when it's done", 'yes, keep going and don\'t stop',
  ]);
  each('resume', goal({ phase: 'paused', reason: 'provider_error' }), nothing, ['yes', 'try again', 'yes, try again', 'retry', 'give it another go', 'yes, but use the other account']);
  each('resume', goal({ phase: 'paused', reason: 'blocked' }), nothing, ['yes']);
  each('end', goal(checkIn), nothing, ['no', 'nope', 'no thanks', "no, that's fine", 'stop', 'stop here', 'cancel', 'end it', "that's enough", "we're done", 'call it a day', 'no, stop']);
  each('end+', goal(checkIn), nothing, ['stop here and summarize', 'Stop here and summarize.', 'wrap it up', 'wrap it up and give me a summary', 'no, just summarize what you have', 'stop and tell me where you are', 'end it and give me a summary']);
  each(null, goal(checkIn), nothing, [
    'yes, wait', 'yes wait', 'wait', 'wait, no', 'pause', 'stop for now', 'yes, stop for now', 'yes, but not yet', 'yes, but let me check first', 'yes, once CI is green', 'yes, tomorrow', 'not now', 'later',
    "yes, but don't resume", "yes, don't resume", "sure, but don't resume", "yes, go ahead, but don't resume", "yes, but don't continue", "yes, but don't do it yet", 'yes, but pause', 'yes, but stop for now', 'yes, but only if I approve',
    'Yes, but keep it paused', 'yes, keep it paused', 'yes, but leave it paused', 'yes, but stay paused', 'yes, but leave it as is', 'yes, but keep the goal paused', 'yes, but put it on hold', 'keep going, but keep it paused', 'keep going with the staging key, but keep it paused',
    'yes, but wait for approval', 'yes, wait for approval', 'yes, wait for confirmation', 'keep going, wait for approval', 'stop here and summarize, but wait for approval', "yes, I'll do it myself",
    "ok, I'll do it myself", 'sure, let me look first', 'no, use the other branch', 'stop, use the other approach', "what's left?", 'yes?', 'thanks', 'finish it',
  ]);
});

test('once an agent has said something, a no may be about that, and its own question keeps its answer', () => {
  each('resume', goal(checkIn), something, ['yes', 'ok', 'sure', 'go ahead', 'continue', 'keep going', 'yes, but skip the footer']);
  each('end', goal(checkIn), something, ['stop', 'stop here', 'end it']);
  each('end+', goal(checkIn), something, ['wrap it up', 'stop here and summarize']);
  each(null, goal(checkIn), something, ['no', 'nope', "that's enough", "we're done", 'continue, what about the token refresh?', 'no, summarize']);

  // "Want me to skip the flaky one?"
  for (const run of [goal(checkIn), goal(mine)]) {
    each(null, run, question, ['yes', 'yes, but skip it', 'ok', 'no', 'stop', 'cancel', 'wrap it up', 'end it', 'continue', 'yes, continue', 'go ahead']);
    each('resume', run, question, ['keep going', 'yes, keep going', 'resume', 'continue the goal']);
    each('end', run, question, ['end the goal']);
  }
  each('end+', goal(checkIn), question, ['stop here and summarize'], 'the words on the button still press it');
  // "How often should the widget refresh?"
  each(null, loop(), question, ['every 30 seconds', 'daily', 'hourly', 'make it hourly', 'do it every day', 'stop', 'cancel it', 'end it']);
  each(1800, loop(), question, ['change the schedule to 30 minutes', 'run the loop every 30 minutes']);
  // Nor is anything bare for the run while someone is mid-reply, and not knowing is the same as a question.
  each(null, goal(checkIn), { ...nothing, busy: true }, ['yes', 'no', 'stop', 'end it', 'wrap it up']);
  each(null, goal(checkIn), {}, ['yes', 'no', 'stop']);
});

test('a working run pauses for any way of saying stop, which can be undone', () => {
  const busy = { ...nothing, busy: true };
  each('pause', goal(), busy, [
    'pause', 'stop', 'Stop!', 'STOP STOP', 'stop...', 'stop for now', 'pause the goal', 'pause this for a bit', 'hold on', 'wait', 'wait, stop', 'wait a sec', 'hang on a minute', 'please stop', 'can you pause?', 'stop here', 'stop working on this', 'halt',
    'abort', 'cancel', 'cancel it', 'kill it', 'stop everything', 'stop the agent', 'end the run', "stop what you're doing", "that's enough for today", 'no, stop', 'you can stop now, thanks', 'I need you to stop', "don't continue", 'give me a minute',
    'pause so I can review', 'hold on, let me check something', 'pause for 10 minutes', 'stop until tomorrow', 'pause until 5pm',
  ]);
  // Anything more is for the agent, which is free to answer once it has stopped.
  each('pause+', goal(), busy, [
    "stop, you're breaking the config", 'stop, what are you doing?', 'stop! why are you deleting that?', 'stop - wrong branch', "stop — that's the wrong branch", 'Stop.\nWrong branch.', "stop you're deleting the wrong files", "stop that's the wrong folder",
    'stop for now, I need to check something', "stop here, that's not what I wanted", "pause for now, I'll be back in an hour", `stop, ${'you keep rewriting the config file and that is not what I asked for. '.repeat(6)}`,
    'pause and summarize', 'stop here and summarize', 'stop and tell me where you are', 'stop now and give me a summary', 'stop and summarize the diff', 'wrap it up', "let's wrap up", 'wrap it up and give me a summary', 'wrap it up and commit',
  ]);
  each('pause', goal(), { ...question, busy: true }, ['stop', 'wait']);
  each(null, goal(), busy, [
    'stop changing the config file', 'stop the server', 'stop asking me that', 'stop using tabs', 'stop when you get to step 3', 'stop it from crashing on launch', 'stop button is too small', "don't pause", "don't stop", 'should I stop?', 'stop?', 'stop, actually keep going',
    'pause the goal, but wait for approval', "pause the goal, but don't do it yet", 'pause the goal, but keep it running',
    'wait for CI before you merge', 'wait until CI is green', "wait, that's the wrong file", 'hold the line', 'hold on to the old config', 'one second timeout is too short', "that's enough logging", 'the tests pause for ten seconds', 'pause the video on the landing page',
    'pause on hover', 'cancel the deployment', 'Cancel, Save and Delete should be right aligned', 'kill the server', 'abort the merge if it conflicts', 'wrap it in a try catch', 'wrap this up in a try/catch', 'wrap up the PR', 'finish it and summarize', 'keep going', 'yes', 'no',
  ]);
});

test('a pause that names its end says so, because nothing starts again by itself', () => {
  const timed = (text) => !!detectRunnerReply(text, goal(), nothing).timed;
  for (const text of ['pause for 10 minutes', 'pause until 5pm', "stop until I'm back", 'pause for 2 hours, I am in a meeting']) assert.equal(timed(text), true, text);
  for (const text of ['pause', 'pause for a minute', 'wait a sec', 'stop for today', "stop, I can't wait until 5pm"]) assert.equal(timed(text), false, text);
});

test('a loop between its runs stops when told to, and "stop" to a busy agent is about its reply', () => {
  each('pause', loop(), nothing, ['pause', 'stop', 'cancel it', 'stop the loop', 'stop checking', 'stop checking CI', 'pause the loop for today', 'cancel the loop for today', 'kill the loop', 'turn off the loop', "don't run it again"]);
  each('pause+', loop(), nothing, ["stop the loop, it's too noisy", 'pause for now, CI is down']);
  each('pause', loop({ phase: 'running' }), { ...nothing, busy: true }, ['stop', 'wait']);
  each(null, loop(), { ...nothing, busy: true }, ['stop', 'pause', 'stop it', 'end it', 'every hour']);
  each('pause', loop(), { ...nothing, busy: true }, ['stop the loop', 'pause the loop']);
  each(null, loop(), nothing, ['wait', 'hold on', "that's enough", 'wrap it up', 'yes', 'keep going', 'stop the server']);
});

test('ending takes the name of the run, or "end it"', () => {
  for (const phase of [{}, checkIn, mine, { phase: 'waiting', reason: 'approval' }]) {
    each('end', goal(phase), {}, ['end the goal', 'End the goal.', 'cancel this goal', 'can you end the goal?', "we're done with this goal", 'stop the goal for good', 'kill the goal', 'delete the goal']);
    each('end+', goal(phase), {}, ['end the goal, it is good enough', 'Cancel the goal and start over', 'end the goal and commit what you have', 'End the goal.\nIt is good enough.']);
  }
  each('end', goal(), nothing, ['end it', 'end this now']);
  each('end+', goal(), nothing, ['end it and give me a summary']);
  each('end', goal(mine), nothing, ['end it']);
  each('end', loop(), nothing, ['end the loop', 'cancel the loop', 'end it']);
  each('end+', loop(), nothing, ['end the loop and tell me what you found', 'end the loop, CI is fixed', 'end the loop and start over']);
});

test('nothing said about code, and nothing taken back, ends a run', () => {
  for (const run of [loop(), loop({ phase: 'running' })]) {
    for (const context of [nothing, { ...nothing, busy: true }]) {
      each(null, run, context, [
        'remove the loop and use map instead', 'you should remove the loop', 'remove the loop', 'remove loop', 'yes, remove that loop', 'remove that loop. It re-renders every frame', 'can you delete the loop and use reduce?', 'drop the loop and use reduce',
        'end the loop and return the total', 'end the loop early', 'end the loop when i > 10', 'end the loop and break out', 'stop the loop after 10 iterations', 'stop the loop and make a function instead', 'close the loop with the design team', "don't end the loop",
      ]);
    }
  }
  each(null, goal(), { ...nothing, busy: true }, [
    'end the goal, but not yet', "End the goal, but don't do it yet", "end the goal, don't do it yet", "end the goal, it is fine, but don't do it yet", "end the goal, but don't end it", 'end the goal, but not right now', 'end the goal, but wait until I approve', 'end the goal, but only if I approve',
    'End the goal, but wait for approval', 'end the goal, wait for approval', 'end the goal and wait for approval', 'end the goal. Wait for approval.', 'end the goal, pending approval', 'end the goal, ask me first', 'end the goal, wait for confirmation', 'end the goal, but keep it running',
    'end the goal. Actually wait', 'end the goal when the tests pass', 'end the goal after this step', 'end the goal tomorrow', 'end the goal, if you can', "don't end the goal", 'you should end the goal',
    'drop goal and assist from the stats table', 'remove the goal and the assist columns', 'delete the goal, keep the assist', 'finish the goal', 'finish the goal and send me a summary', 'the end goal is speed', 'end the paragraph there', 'end this section with a summary',
  ]);
});

test('a run waiting on an approval is never approved, resumed or paused by chat', () => {
  const waiting = { phase: 'waiting', reason: 'approval', pendingRequestId: 'req-1' };
  each(null, goal(waiting), nothing, ['yes', 'ok', 'approve', 'approved', 'keep going', 'continue', 'go ahead', 'pause', 'stop', 'no', 'end it', 'stop here and summarize']);
  each(null, loop(waiting), nothing, ['every 30 minutes', 'keep going']);
});

test('a loop takes a new schedule in plain words', () => {
  for (const over of [{}, mine, checkIn]) {
    for (const [seconds, lines] of [
      [1800, ['every 30 minutes', 'Every 30 min instead', 'every half hour', 'change the schedule to 30 minutes']], [90, ['every 90s']], [7200, ['every 2 hours', 'slow it down to every 2h']],
      [3600, ['every hour', 'hourly', 'make it hourly', 'run it every hour from now on', 'can you check every hour instead?', 'once an hour', 'check every hour, and only tell me when it is red']],
      [86400, ['every day', 'daily', 'set it to daily']], [300, ['change it to every 5 minutes']], [2700, ['set the interval to 45 minutes']], [1200, ['change the schedule to every twenty minutes']], [600, ['go back to every ten minutes']],
    ]) each(seconds, loop(over), nothing, lines);
  }
  each(null, loop(), nothing, [
    'make it 5 minutes', 'every test should pass', 'every hour the backup runs', 'every hour, I think', 'every 30 minutes?', 'check the CI every 5 minutes and email me', '30 minutes', 'every time it fails', 'it runs every hour',
    'update it every 30 seconds', 'go over it every day', 'do that every hour',
    'Change the loop to every 10 seconds, but only if I approve', 'change the loop to every 10 seconds, if I approve', 'change the loop to every 10 seconds. Only if I approve', "change the loop to every 10 seconds, but don't do it yet", 'change the loop to every 10 seconds, but not yet', 'set the schedule to 30 minutes, only if I approve', 'set the interval to 30 minutes, actually never mind',
    'Change the loop to every 10 seconds, but wait for approval', 'change the loop to every 10 seconds, wait for approval', 'change the loop to every 10 seconds and wait for approval', 'change the loop to every 10 seconds. Wait for approval.', 'set the schedule to 30 minutes, wait for confirmation', 'change the loop to every 10 seconds, pending approval', 'change the loop to every 10 seconds, but check with me first',
  ]);
  each(null, goal(), nothing, ['every 30 minutes', 'hourly', 'make it hourly']);
});

test('a schedule Deck cannot keep is refused out loud, never quietly changed to one it can', () => {
  for (const text of ['every 5 seconds', 'every 2 days', 'weekly', 'every week']) {
    const reply = detectRunnerReply(text, loop(), nothing);
    assert.equal(reply?.action, 'none', text);
    assert.match(reply.problem, /10 seconds to every 24 hours\. This one still runs every 10 minutes\./);
  }
});

test('chat cannot spend past a used-up limit', () => {
  for (const limitKind of ['cost', 'invocations', null]) {
    const spent = goal({ phase: 'paused', reason: 'limit', limitKind });
    for (const text of ['keep going', 'yes', 'continue', 'yes, but skip the footer', 'try again']) {
      const reply = detectRunnerReply(text, spent, nothing);
      assert.equal(reply?.action, 'none', `${text} at ${limitKind}`);
      assert.match(reply.problem, /used up its limit/);
    }
    each(null, spent, nothing, ['continue to explain why it stopped', 'the $5 plan is too small']);
    each('end+', spent, nothing, ['stop here and summarize']);
  }
  // Naming the amount, even in the button's own words, does not press it. It says which button to press.
  const spent = goal({ phase: 'paused', reason: 'limit', limitKind: 'cost', limits: { lifetimeMs: 7_200_000, maxCostMicros: 5_000_000 } });
  for (const text of ['Keep going with another $5.00', 'keep going', 'another $5', 'add 5 dollars']) assert.match(detectRunnerReply(text, spent, nothing)?.problem, /Press “Keep going with another \$5\.00”/, text);
});

test('a message to someone else, or about the other kind, is not for the run', () => {
  const who = { ...nothing, workers: ['claude', 'claude-2'] };
  each('resume', goal(mine), who, ['@claude keep going', 'claude, keep going', 'keep going claude', '@Claude, continue', '@all keep going', '@claude-2 keep going']);
  each(null, goal(mine), who, ['@codex keep going', '@claude @codex keep going']);
  each('pause', goal(), who, ['@claude stop', 'stop, claude']);
  each('pause+', goal(), who, ['stop. @codex can take it from here']);
  each(null, goal(), who, ['@codex stop', 'stop @codex', 'codex, stop']);
  each(null, goal(), nothing, ['end the loop', 'pause the loop', 'stop the loop']);
  each(null, loop(), nothing, ['end the goal', 'pause the goal']);
});

test('a finished, dismissed or missing run takes no instructions', () => {
  for (const run of [null, goal({ phase: 'completed' }), goal({ phase: 'ended' }), goal({ ...mine, dismissed: true })]) each(null, run, nothing, ['keep going', 'stop', 'end the goal', 'yes']);
});

test('an instruction is only asked again of a run it still fits', () => {
  const fits = (action, run) => replyStillFits({ action }, run);
  assert.deepEqual([goal(), loop(), goal(mine), goal({ phase: 'waiting' }), goal({ phase: 'completed' })].map((run) => fits('pause', run)), [true, true, false, false, false]);
  assert.deepEqual([goal(checkIn), goal(), goal({ phase: 'paused', reason: 'limit', limitKind: 'cost' })].map((run) => fits('resume', run)), [true, false, false]);
  assert.deepEqual([goal(), goal(mine), goal({ phase: 'ended' })].map((run) => fits('end', run)), [true, true, false]);
  assert.deepEqual([loop(), goal()].map((run) => fits('interval', run)), [true, false]);
});
