import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runnerNote, saidSince } from '../src/runner/notes.ts';

const note = (text, id = 'apex-agent') => ({ seq: 7, speaker: { kind: 'bot', id }, text });
const read = (text) => runnerNote(note(text));
/** The line as it reads on screen. */
const line = (text) => { const { line, detail } = read(text); return [line, detail].filter(Boolean).join(' '); };
const runtime = readFileSync('crates/apex-host/src/runner/runtime.rs', 'utf8');
const host = readFileSync('crates/apex-host/src/host.rs', 'utf8');
/** Fill a Rust format string's holes in order, so these tests read what the host really writes. */
const filled = (format, ...values) => format.replace(/\{[a-z]*\}/g, () => values.shift()).replaceAll('\\n', '\n');
const pinned = (source, format) => { assert.ok(source.includes(format), `the host still writes: ${format}`); return format; };

test('the words that started a run are the person\'s own', () => {
  assert.deepEqual(read(filled(pinned(host, 'Goal started: {}'), 'Fix the tests\n\nLeave the config alone.')), { event: 'started', kind: 'goal', words: 'Fix the tests\n\nLeave the config alone.' });
  assert.deepEqual(read(filled(pinned(host, 'Loop started (every {}): {}'), '10m', 'Check CI (every branch)')), { event: 'started', kind: 'loop', every: 'every 10 minutes', words: 'Check CI (every branch)' });
  assert.deepEqual(read('Goal started: Fix the tests\nWorking: Claude · 30 turns [Runner runner-run-0]'), { event: 'started', kind: 'goal', words: 'Fix the tests' }, 'threads from older hosts read the same');
});

test('check-ins, pauses and endings become one plain line with no ids', () => {
  const checkIn = pinned(runtime, "Still working on the {what} after {why}{again}. Keep going, or end it and I'll summarize. [Runner {} checked in]");
  assert.deepEqual(read(filled(checkIn, 'goal', '30 turns in', '', 'runner-run-0-1')), { event: 'checked_in', id: 'runner-run-0-1', line: 'Checked in', detail: 'after 30 turns' });
  assert.equal(line(filled(checkIn, 'loop', '10080 minutes in', ' (check-in 2)', 'r')), 'Checked in after 7 days');
  assert.equal(line(filled(checkIn, 'goal', '120 minutes in', '', 'r')), 'Checked in after 2 hours');

  const paused = pinned(runtime, 'Paused at the {cap} guard after {} {}. Resume needs a higher cap. [Runner {} paused]');
  assert.deepEqual(read(filled(paused, '$5.00', '12', 'turns', 'r')), { event: 'paused', id: 'r', line: 'Paused', detail: 'after 12 turns because the $5.00 budget ran out' });
  assert.equal(line(filled(paused, '120 calls', '1', 'runs', 'r')), 'Paused after 1 run because the 120 calls ran out');
  assert.equal(line(filled(paused, '$5.00', '0', 'turns', 'r')), 'Paused because the $5.00 budget ran out');

  const ended = pinned(host, '{} ended. {} turns/runs · {} calls. Progress and history retained. [Runner {} ended]');
  assert.deepEqual(read(filled(ended, 'Goal', '3', '5', 'r')), { event: 'ended', id: 'r', line: 'Goal ended', detail: 'after 3 turns' });
  assert.equal(line(filled(ended, 'Loop', '0', '0', 'r')), 'Loop ended');
});

test('a finished run keeps its result and the caveat a click away', () => {
  const finished = pinned(runtime, '{} finished · {} {} · {} calls · {}.\\n{}\\n{}');
  const caveat = filled(pinned(runtime, 'Completion is reported evidence unless configured checks or a checker confirmed it. Review runner changes for attributable files. [Runner {} completed]'), 'r');
  const result = read(filled(finished, 'Goal', '4', 'turns', '6', '$0.42', 'All 18 tests pass.\nThe retry delay is fixed.', caveat));
  assert.equal(result.event, 'finished');
  assert.deepEqual([result.line, result.detail], ['Goal finished', 'after 4 turns']);
  assert.match(result.more, /^All 18 tests pass\.\nThe retry delay is fixed\.\n\n6 model calls · \$0\.42\. Completion is reported evidence/);
  assert.doesNotMatch(result.more, /\[Runner/);
});

test('anything else stays exactly as it was written', () => {
  for (const text of ['Task started: tidy the docs', 'Goal started:', 'hello', 'Goal ended. Thanks!']) assert.equal(read(text), null, text);
  assert.equal(runnerNote(note('Goal started: Fix it', 'claude')), null, 'an agent quoting a note is only an agent');
  assert.equal(runnerNote({ seq: 1, speaker: { kind: 'human' }, text: 'Goal started: Fix it' }), null);
  assert.equal(runnerNote(note('Goal started: Fix it'), [{ id: 'apex-agent' }]), null, 'so is a real agent with that id');
});

test('what was said last decides who a bare yes is for', () => {
  const run = { id: 'r', workers: ['claude'], replySeqs: [3, 7] };
  const since = (text, id = 'claude', seq = 9) => saidSince(run, { seq, speaker: { kind: 'bot', id }, text });
  assert.equal(since("Still working on the goal after 30 turns in. Keep going, or end it and I'll summarize. [Runner r checked in]", 'apex-agent'), 'nothing');
  assert.equal(since('Goal started: Should the retry be longer?', 'apex-agent'), 'nothing', 'its first turn failed, so the question on screen is all there is');
  assert.equal(saidSince(run, { seq: 9, speaker: { kind: 'human' }, text: 'What is left?' }), 'nothing', 'nobody has answered since');
  assert.equal(since('The retry tests pass now.', 'claude', 7), 'nothing', 'its own last reply, right before it paused');
  assert.equal(since('The docs are updated.'), 'something', 'an ordinary reply since');

  assert.equal(since('Two tests are left. Want me to skip the flaky one?'), 'a question');
  assert.equal(since('Should I use the staging key?', 'claude', 7), 'a question', 'even in its own reply');
  assert.equal(since('**Shall I go on?**\n\nThe rest is done.'), 'a question');
  assert.equal(since('I looked at the docs.', 'codex'), 'a question', 'that one is not the run\'s to answer for');
  assert.equal(saidSince(run, null), 'a question', 'nothing to go by');
  for (const text of ['See https://example.com/list?page=2 for the rest.', 'I changed `ready ? a : b` there.', '```ts\nconst x = ready ? a : b;\n```\nThat was it.']) assert.equal(since(text), 'something', text);
});
