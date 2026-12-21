import test from 'node:test';
import assert from 'node:assert/strict';

import { detectRunnerProposal } from '../src/runner/proposal.ts';

// --- goals ---------------------------------------------------------------

test('goal wording is detected', () => {
  for (const text of [
    'keep working until the tests pass',
    'goal: fix the build',
    'start a goal to get CI green',
    "don't stop until the migration is done",
    'work until the linter is clean',
  ]) {
    const p = detectRunnerProposal(text);
    assert.ok(p, `expected a proposal for ${JSON.stringify(text)}`);
    assert.equal(p.kind, 'goal');
    assert.ok(p.label.length > 0);
    assert.equal(p.intervalSeconds, undefined, 'goals carry no cadence');
  }
});

test('goal labels drop the scaffolding', () => {
  assert.equal(detectRunnerProposal('goal: fix the build').label, 'Fix the build');
  assert.equal(detectRunnerProposal('start a goal to fix the build').label, 'Fix the build');
});

// --- loops with exact intervals ------------------------------------------

test('loop cadences keep exact seconds', () => {
  const cases = [
    ['check CI every 45 seconds', 45, '45s'],
    ['ping me every 90 seconds', 90, '90s'],
    ['check CI every 10 minutes', 600, '10m'],
    ['ping me hourly', 3600, '1h'],
    ['run the smoke test every hour', 3600, '1h'],
    ['check the deploy daily', 86_400, '24h'],
  ];
  for (const [text, seconds, shown] of cases) {
    const p = detectRunnerProposal(text);
    assert.ok(p, `expected a proposal for ${JSON.stringify(text)}`);
    assert.equal(p.kind, 'loop');
    assert.equal(p.intervalSeconds, seconds);
    assert.ok(p.label.includes(`every ${shown}`), `label ${p.label} should show ${shown}`);
  }
});

test('explicit loop start is detected', () => {
  const p = detectRunnerProposal('start a loop that checks CI every 10 minutes');
  assert.ok(p);
  assert.equal(p.kind, 'loop');
  assert.equal(p.intervalSeconds, 600);
  assert.equal(p.label, 'Checks CI every 10m');
});

test('a bare loop start falls back to a ten minute cadence', () => {
  const p = detectRunnerProposal('loop: check the build');
  assert.ok(p);
  assert.equal(p.kind, 'loop');
  assert.equal(p.intervalSeconds, 600);
});

// --- out-of-range cadences -----------------------------------------------

test('cadences clamp to the supported range', () => {
  assert.equal(detectRunnerProposal('check CI every 5 seconds').intervalSeconds, 10);
  assert.equal(detectRunnerProposal('check CI every 3 days').intervalSeconds, 86_400);
  assert.equal(detectRunnerProposal('check CI every 90 minutes').intervalSeconds, 5400);
});

// --- things that are not proposals ---------------------------------------

test('questions without a cadence or goal are ignored', () => {
  for (const text of [
    'what does the loop do?',
    'how does a goal work?',
    'does this keep running?',
    'can you explain the check-ins?',
  ]) {
    assert.equal(detectRunnerProposal(text), null, text);
  }
});

test('questions that name a cadence are still proposals', () => {
  const p = detectRunnerProposal('can you check CI every 10 minutes?');
  assert.ok(p);
  assert.equal(p.kind, 'loop');
  assert.equal(p.intervalSeconds, 600);
});

test('past-tense references are ignored', () => {
  for (const text of [
    'I started a loop yesterday to check CI',
    'the goal ran for two hours earlier',
    'we have been running this since last week',
  ]) {
    assert.equal(detectRunnerProposal(text), null, text);
  }
});

test('ordinary chat is ignored', () => {
  for (const text of ['thanks, looks good', 'hi', '', '   ', 'one']) {
    assert.equal(detectRunnerProposal(text), null, JSON.stringify(text));
  }
});

// --- regression: bare "start"/"begin" is not a goal ----------------------

test('a bare start or begin without goal wording stays quiet', () => {
  for (const text of [
    'start the server',
    'start a timer',
    'begin reading the docs',
    'start it again',
    'begin with the second file',
  ]) {
    assert.equal(detectRunnerProposal(text), null, text);
  }
});

test('start still proposes when it names a goal, a loop or a cadence', () => {
  assert.equal(detectRunnerProposal('start a goal to fix the build').kind, 'goal');
  assert.equal(detectRunnerProposal('start a loop that checks CI every 10 minutes').kind, 'loop');
  assert.equal(detectRunnerProposal('start checking CI every 10 minutes').kind, 'loop');
});

// --- regression: questions with goal wording stay quiet -------------------

test('questions about past or ongoing work do not propose', () => {
  for (const text of [
    'why did it keep working until noon?',
    'why is it still going until now?',
    'did it keep going until the end?',
    'was it working until 3?',
  ]) {
    assert.equal(detectRunnerProposal(text), null, text);
  }
});

// --- regression: a cadence beats goal wording -----------------------------

test('keep plus a cadence makes a loop, not a goal', () => {
  const p = detectRunnerProposal('keep checking CI every 10 minutes');
  assert.ok(p);
  assert.equal(p.kind, 'loop');
  assert.equal(p.intervalSeconds, 600);
  assert.ok(p.label.includes('every 10m'), p.label);
});

test('explicit goal wording still wins over a cadence', () => {
  const p = detectRunnerProposal('goal: get CI green every time');
  assert.ok(p);
  assert.equal(p.kind, 'goal');
});

test('an active runner suppresses proposals', () => {
  assert.equal(
    detectRunnerProposal('keep working until the tests pass', { hasActiveRunner: true }),
    null,
  );
  assert.equal(
    detectRunnerProposal('check CI every 10 minutes', { hasActiveRunner: true }),
    null,
  );
});

test('detection is a proposal, never a start', () => {
  const p = detectRunnerProposal('check CI every 10 minutes');
  assert.deepEqual(Object.keys(p).sort(), ['intervalSeconds', 'kind', 'label']);
});
