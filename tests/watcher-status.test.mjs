import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { transform } from 'sucrase';
import { backgroundCommandLabel, headLine, hostOfRoomKey, hostRoomKey, replaceHostBackgroundCommands, threadStatusOf } from '../src/composerStatus.ts';
import { prWatchStatus } from '../src/gitChanges.ts';
import { machineThreadHost, machineThreadKey } from '../src/phone/chatRoutes.ts';

function loadTsx(relativePath, bindings) {
  const source = fs.readFileSync(new URL(relativePath, import.meta.url), 'utf8');
  const stripped = source
    .replace(/^import .*;\n/gm, '')
    .replace(/export function /g, 'function ')
    .replace(/export type .*\n/g, '');
  const code = transform(stripped, { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
  return new Function('React', ...Object.keys(bindings), `${code}\nreturn { ThreadGitActions };`)(React, ...Object.values(bindings));
}

const { ThreadGitActions } = loadTsx('../src/ThreadGitActions.tsx', { prWatchStatus });

test('backgroundCommandLabel formats running and delivering commands on one capped line', () => {
  assert.equal(
    backgroundCommandLabel({ command: 'cargo test\n  --workspace', status: 'running' }),
    'Watching: cargo test --workspace',
  );
  assert.equal(
    backgroundCommandLabel({ command: 'npm run build', status: 'delivering' }),
    'Finishing: npm run build',
  );
  const long = backgroundCommandLabel({ command: 'x'.repeat(120), status: 'running' });
  assert.ok(long.startsWith('Watching: ') && long.endsWith('…'));
  assert.ok(long.length <= 'Watching: '.length + 64);
});

test('headLine and threadStatusOf report background watchers without triggering silence warnings', () => {
  const bots = [{ id: 'negron', display_name: 'Negron' }, { id: 'helius', display_name: 'Helius' }];
  const status = threadStatusOf(bots, [], [], ['negron']);
  assert.deepEqual(status.watching, ['Negron']);
  assert.deepEqual(status.replying, []);
  assert.equal(status.text, '2 agents · watching');

  // Even after 10 minutes, heardAt: null ensures quietLine does not fire on a background watcher.
  const tenMin = 10 * 60_000;
  assert.equal(
    headLine(2, [{ name: 'Negron', doing: 'Watching: cargo test', startedAt: 1000, heardAt: null, watching: true }], 1000 + tenMin),
    'Negron · Watching: cargo test · 10m 00s',
  );
  assert.equal(
    headLine(2, [
      { name: 'Negron', doing: 'Watching: cargo test', startedAt: 1000, heardAt: null, watching: true },
      { name: 'Helius', doing: 'Watching: npm test', startedAt: 2000, heardAt: null, watching: true },
    ], 5000),
    '2 watching · Negron: Watching: cargo test',
  );
});

test('prWatchStatus and ThreadGitActions surface PR watch state before merge is requested', () => {
  assert.equal(prWatchStatus({ pr: 418, state: 'watching', wakesUsed: 0, maxWakes: 3 }), 'Watching PR #418');
  assert.equal(prWatchStatus({ pr: 418, state: 'passed', wakesUsed: 0, maxWakes: 3 }), 'Watching PR #418 · Checks passed');
  assert.equal(
    prWatchStatus({ pr: 418, state: 'failed', wakesUsed: 1, maxWakes: 3, detail: 'tsc' }),
    'Watching PR #418 · Check failed (tsc) · 1/3 wakes used',
  );
  assert.equal(
    prWatchStatus({ pr: 418, state: 'conflict', wakesUsed: 0, maxWakes: 3 }),
    'Watching PR #418 · Conflicts with main',
  );
  assert.equal(
    prWatchStatus({ pr: 418, state: 'gave_up', wakesUsed: 3, maxWakes: 3 }),
    'PR #418 · Auto-fix paused (3/3 wakes used)',
  );

  const baseState = {
    root: '/repo', head: 'a'.repeat(40), tree: 't', branch: 'fix/watcher', target: 'main', targetHead: 'b'.repeat(40),
    ahead: 1, behind: 0, files: [], checksPassed: false, clean: true, originRepo: 'org/repo',
    workflow: {
      head: 'a'.repeat(40), branch: 'fix/watcher', root: '/repo', repo: 'org/repo', builder: 'negron', builder_model: '',
      reviewer: null, phase: 'ready', generation: 0, pr: 418, detail: 'Waiting for checks', pushed: true, fix_requested: false,
    },
    prWatch: { pr: 418, state: 'watching', wakesUsed: 0, maxWakes: 3 },
  };
  const html = renderToStaticMarkup(React.createElement(ThreadGitActions, {
    state: baseState, blocked: false, perform: async () => {}, status: '', error: '',
  }));
  assert.match(html, /Watching PR #418/);
  assert.doesNotMatch(html, /Waiting for checks/);

  const reviewedHtml = renderToStaticMarkup(React.createElement(ThreadGitActions, {
    state: {
      ...baseState,
      workflow: { ...baseState.workflow, detail: 'Review passed for aaaaaaaa.' },
      prWatch: { pr: 418, state: 'passed', wakesUsed: 0, maxWakes: 3 },
    },
    blocked: false, perform: async () => {}, status: '', error: '',
  }));
  assert.match(reviewedHtml, /Review passed for aaaaaaaa\. · Watching PR #418 · Checks passed/);
});

test('AssistantProjects watchLine reports Checking… when monitor.activeCheck is set', () => {
  const source = fs.readFileSync(new URL('../src/AssistantProjects.tsx', import.meta.url), 'utf8');
  const match = source.match(/const watchLine=\(item:AssistantProjectItem\)=>[^\n]+;/);
  assert.ok(match, 'watchLine helper exists in AssistantProjects.tsx');
  const compiled = transform(match[0], { transforms: ['typescript'], disableESTransforms: true }).code;
  const makeWatchLine = (watches, profiles) =>
    new Function('watches', 'profiles', 'projectIdentityKey', `${compiled}\nreturn watchLine;`)(
      watches, profiles, (project) => project.workspaceId,
    );
  const item = { project: { workspaceId: 'ws-1' } };
  const profiles = [{ id: 'p-1', display_name: 'Opus' }];

  assert.equal(makeWatchLine({ 'ws-1': { checksOff: false, paused: false, profileId: 'p-1', activeCheck: { id: 'c1', revision: 1, startedAt: 100 } } }, profiles)(item), 'Checking… · Opus');
  assert.equal(makeWatchLine({ 'ws-1': { checksOff: false, paused: false, profileId: 'p-1', activeCheck: null } }, profiles)(item), 'Watching · Opus');
  assert.equal(makeWatchLine({ 'ws-1': { checksOff: false, paused: true, profileId: 'p-1', activeCheck: { id: 'c1', revision: 1, startedAt: 100 } } }, profiles)(item), 'Paused · Opus');
  assert.equal(makeWatchLine({ 'ws-1': { checksOff: true, paused: false, profileId: 'p-1', activeCheck: null } }, profiles)(item), 'Not watching');
});

test('replaceHostBackgroundCommands drops finished commands on reconnect and preserves other hosts', () => {
  const cmdA = { id: 'cw-a', bot: 'negron', command: 'cargo test', startedMs: 1000, status: 'running' };
  const cmdB = { id: 'cw-b', bot: 'helius', command: 'npm test', startedMs: 2000, status: 'running' };
  const cmdNew = { id: 'cw-new', bot: 'negron', command: 'npm run build', startedMs: 3000, status: 'running' };

  assert.equal(machineThreadKey('ssh:box-1', 'room-1'), hostRoomKey('ssh:box-1', 'room-1'));
  assert.equal(machineThreadHost(machineThreadKey('ssh:box-1', 'room-1')), 'ssh:box-1');
  assert.equal(hostOfRoomKey('not-json'), null);
  assert.equal(hostOfRoomKey('["only-one"]'), null);

  const initial = {
    [machineThreadKey('local', 'room-1')]: [cmdA],
    [machineThreadKey('ssh:box-1', 'room-1')]: [cmdB],
  };

  // Reconnecting `local` after `room-1` finished drops the stale `local` entry without touching `ssh:box-1`.
  const afterFinish = replaceHostBackgroundCommands(initial, 'local', {});
  assert.deepEqual(afterFinish, {
    [machineThreadKey('ssh:box-1', 'room-1')]: [cmdB],
  });

  // Reconnecting a host whose id contains a colon replaces only its own rooms.
  const afterColonHostUpdate = replaceHostBackgroundCommands(afterFinish, 'ssh:box-1', { 'room-2': [cmdNew], 'room-1': [] });
  assert.deepEqual(afterColonHostUpdate, {
    [machineThreadKey('ssh:box-1', 'room-2')]: [cmdNew],
  });
});
