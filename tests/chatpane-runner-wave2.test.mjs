import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const chatPane = readFileSync('src/ChatPane.tsx', 'utf8');

test('ChatPane replaces legacy welded runner components with Wave 2 components', () => {
  assert.doesNotMatch(chatPane, /import\s+\{\s*RunnerWork\s*\}/);
  assert.doesNotMatch(chatPane, /import\s+\{\s*RunnerDrawer\s*\}/);
  assert.doesNotMatch(chatPane, /import\s+\{\s*RunnerSetup\s*\}/);
  assert.doesNotMatch(chatPane, /<RunnerWork\b/);
  assert.doesNotMatch(chatPane, /<RunnerDrawer\b/);
  assert.doesNotMatch(chatPane, /<RunnerSetup\b/);

  assert.match(chatPane, /<RunnerProgressLine\b/);
  assert.match(chatPane, /<RunnerControlsView\b/);
  assert.match(chatPane, /<RunnerStartBar\b/);
});

test('RunnerStartBar sits detached above ThreadComposerBox, never inside it', () => {
  const startBarIdx = chatPane.indexOf('<RunnerStartBar');
  const composerIdx = chatPane.indexOf('<ThreadComposerBox');
  assert.ok(startBarIdx > 0, 'RunnerStartBar should be rendered');
  assert.ok(composerIdx > 0, 'ThreadComposerBox should be rendered');
  assert.ok(startBarIdx < composerIdx, 'RunnerStartBar must be detached above ThreadComposerBox');
});

test('ordinary Send never bypasses explicit Start for an armed runner', () => {
  assert.doesNotMatch(chatPane, /if\s*\(\s*runnerMode\s*\)\s*(?:\{\s*)?return\s+runCommand\(/);
});

test('runnerClear is scoped to the exact runner ID and reset on room/runner change', () => {
  assert.match(chatPane, /useRef<string\s*\|\s*null>\(null\)/);
  assert.match(chatPane, /runnerClear\.current\s*===\s*runner\.id/);
  assert.match(chatPane, /\[pane\.id,\s*runner\?\.id\]/);
});

test('schedule edits use mutateRunnerDetailed and handle conflicts without resuming', () => {
  assert.match(chatPane, /mutateRunnerDetailed\(backend,\s*pane\.id,\s*runner,\s*'update_interval',\s*undefined,\s*seconds\)/);
  assert.match(chatPane, /if\s*\(conflict\)\s*\{\s*setRunner\(conflict\)/);
});

test('goal and loop starts use kind-specific defaultLimitsForKind', () => {
  assert.match(chatPane, /defaultLimitsForKind\(command\.name\)/);
  assert.doesNotMatch(chatPane, /useState\(defaultLimits\)/);
});

test('single RunnerProgressLine renders once for non-dismissed runners, independent of replySeqs', () => {
  const occurrences = chatPane.match(/<RunnerProgressLine\b/g) ?? [];
  assert.equal(occurrences.length, 1, 'RunnerProgressLine should be mounted in one place');
  assert.match(chatPane, /runner && !runner\.dismissed && <RunnerProgressLine\b/);
  assert.doesNotMatch(chatPane, /runner\.replySeqs\?\.includes\(entry\.message\.seq\)/);
});

test('runnerSlot portal guards dismissed snapshots and pane ownership', () => {
  assert.match(chatPane, /details\?\.target === pane\.id && runner && !runner\.dismissed && runnerSlot && createPortal\(/);
});
