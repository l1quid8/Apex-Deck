import { useWorktreePreferences } from '../src/worktreePreferences.ts';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { execFileSync, spawnSync } from 'node:child_process';
import os from 'node:os';
import { mkdtempSync, rmSync } from 'node:fs';
import path from 'node:path';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { transform } from 'sucrase';

const source = await fs.readFile(new URL('../src/RightWorktrees.tsx', import.meta.url), 'utf8');
const code = transform(source.replace(/^import .*;\n/gm, '').replace(/export function/g, 'function'), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const { RightWorktreesTab, WorktreeRow, worktreeErrorMessage, worktreeHome } = new Function('useWorktreePreferences', 'React', 'useEffect', 'useRef', 'useState', code + '; return { RightWorktreesTab, WorktreeRow, worktreeErrorMessage, worktreeHome };')(useWorktreePreferences, React, React.useEffect, React.useRef, React.useState);
const render = (node) => renderToStaticMarkup(node);
const row = (overrides = {}) => ({ path: '/repo', head: '12345678abcdef', branch: 'main', main: false, locked: false, prunable: false, changes: 0, task: false, ...overrides });

test('worktree rows show branch, full path title, and state labels', () => {
  const html = render(React.createElement(WorktreeRow, { item: row({ branch: null, main: true, changes: 3, locked: true, task: true }), busy: false, confirm: false, onOpen() {}, onRemove() {}, onCancel() {} }));
  for (const text of ['detached · 12345678', 'Main', 'Changes · 3', 'Locked', 'Assistant task']) assert.ok(html.includes(text), text);
  assert.match(html, /title="\/repo"/);
  assert.doesNotMatch(html, />Remove</);
});

test('main and ApexAgent task rows cannot be removed', () => {
  for (const item of [row({ main: true }), row({ task: true })]) {
    const html = render(React.createElement(WorktreeRow, { item, busy: false, confirm: false, onOpen() {}, onRemove() {}, onCancel() {} }));
    assert.doesNotMatch(html, />Remove</);
  }
});

test('present rows offer Prune and Remove; missing rows offer Prune only', () => {
  const noop = () => {};
  const present = render(React.createElement(WorktreeRow, { item: row(), busy: false, confirm: false, onOpen: noop, onRemove: noop, onPrune: noop, onCancel: noop }));
  assert.match(present, /<summary[^>]*aria-label="Worktree actions"/);
  assert.match(present, /<details[^>]*>[\s\S]*>Open folder<[\s\S]*<hr\s*\/?>[\s\S]*>Remove<[\s\S]*>Prune<[\s\S]*<\/details>/);
  assert.match(present, />Prune</);
  assert.match(present, />Remove</);
  const missing = render(React.createElement(WorktreeRow, { item: row({ prunable: true }), busy: false, confirm: false, onOpen: noop, onRemove: noop, onPrune: noop, onCancel: noop }));
  assert.match(missing, />Prune</);
  assert.doesNotMatch(missing, />Remove</);
});

test('main and ApexAgent task rows offer neither Prune nor Remove', () => {
  const noop = () => {};
  for (const item of [row({ main: true }), row({ task: true })]) {
    const html = render(React.createElement(WorktreeRow, { item, busy: false, confirm: false, onOpen: noop, onRemove: noop, onPrune: noop, onCancel: noop }));
    assert.doesNotMatch(html, />Remove</);
    assert.doesNotMatch(html, />Prune</);
  }
});

test('has-changes confirmation retries pruning with force', () => {
  let force;
  const tree = WorktreeRow({ item: row(), busy: false, confirm: false, pruneConfirm: true, onOpen() {}, onRemove() {}, onPrune(value) { force = value; }, onCancel() {} });
  const find = (node) => { if (!node || typeof node !== 'object') return null; if (node.type === 'button' && node.props.children === 'Prune anyway') return node; for (const child of React.Children.toArray(node.props?.children)) { const found = find(child); if (found) return found; } return null; };
  find(tree).props.onClick();
  assert.equal(force, true);
});

test('has-changes confirmation retries removal with force', () => {
  let force;
  const tree = WorktreeRow({ item: row(), busy: false, confirm: true, onOpen() {}, onRemove(value) { force = value; }, onCancel() {} });
  const find = (node) => { if (!node || typeof node !== 'object') return null; if (node.type === 'button' && node.props.children === 'Remove anyway') return node; for (const child of React.Children.toArray(node.props?.children)) { const found = find(child); if (found) return found; } return null; };
  find(tree).props.onClick();
  assert.equal(force, true);
});

test('empty root and offline states are visible', () => {
  const noRoot = render(React.createElement(RightWorktreesTab, { root: null, backend: null, visible: true, onOpen() {} }));
  const offline = render(React.createElement(RightWorktreesTab, { root: '/repo', backend: null, visible: true, onOpen() {} }));
  assert.match(noRoot, /This project has no folder/);
  assert.match(offline, /This project machine is unavailable/);
});

test('old service errors get a plain update message and other errors never expose service text', () => {
  assert.equal(worktreeErrorMessage(new Error("unknown variant `worktree_list`, expected one of `session_load`")), "This machine's Deck service is out of date. Update Deck to manage worktrees.");
  assert.equal(worktreeErrorMessage(new Error('git path /private/repo: permission denied')), "Couldn't manage worktrees. Check the service and try again.");
});

const GENERIC = "Couldn't manage worktrees. Check the service and try again.";

test("the service's safe refusals are shown as written, and only when they match whole", async () => {
  const rust = (await Promise.all(['worktrees.rs', 'bot_copies_ui.rs'].map((file) => fs.readFile(new URL('../crates/apex-host/src/' + file, import.meta.url), 'utf8')))).join('\n');
  const list = source.match(/const SAFE_ERRORS = \[([\s\S]*?)\n\];/)[1].trim().split('\n').map((line) => JSON.parse(line.trim().replace(/,$/, '')));
  assert.ok(list.includes('Enter a valid branch name.'));
  for (const message of list) {
    assert.ok(rust.includes('"' + message + '"'), 'the service still says: ' + message);
    // The desktop gets an Error; other shells reject with the bare string.
    assert.equal(worktreeErrorMessage(new Error(message)), message);
    assert.equal(worktreeErrorMessage(message), message);
    assert.equal(worktreeErrorMessage(new Error(message + ' /private/repo')), GENERIC);
    assert.equal(worktreeErrorMessage(new Error('/private/repo: ' + message)), GENERIC);
  }
});

test('Git failures get plain wording, from real Git output, without its paths', () => {
  const temp = mkdtempSync(path.join(os.tmpdir(), 'private-worktree-errors-'));
  const repo = path.join(temp, 'repo');
  const env = { ...process.env, LC_ALL: 'C', LANGUAGE: 'C', GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null' };
  const git = (...args) => execFileSync('git', ['-C', repo, ...args], { env, stdio: 'pipe' });
  // What the host passes on: Git's whole stderr, trimmed.
  const refused = (...args) => {
    const out = spawnSync('git', ['-C', repo, ...args], { env, encoding: 'utf8' });
    assert.notEqual(out.status, 0, args.join(' '));
    return new Error(out.stderr.trim());
  };
  const says = (error, expected, request) => {
    assert.equal(worktreeErrorMessage(error, request), expected, error.message);
  };
  try {
    execFileSync('git', ['init', '-q', '-b', 'main', repo], { env });
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.com', 'commit', '-q', '--allow-empty', '-m', 'seed');
    git('branch', 'used');
    git('branch', 'dir/child');
    const at = (name) => path.join(temp, name);
    says(refused('worktree', 'add', '-b', 'used', '--', at('a')), 'That branch already exists. Choose another name, or switch to Existing branch.');
    const clash = 'That branch name clashes with an existing branch. Choose another name.';
    says(refused('worktree', 'add', '-b', 'dir', '--', at('b')), clash);
    says(refused('worktree', 'add', '-b', 'used/more', '--', at('c')), clash);
    const missing = refused('rev-parse', '--verify', '--end-of-options', 'nope^{commit}');
    says(missing, 'That starting point wasn’t found. Enter an existing branch, tag or commit.', { newBranch: true });
    says(missing, 'That branch wasn’t found. Check the name, or switch to New branch.', { newBranch: false });
    says(missing, GENERIC);
    const open = 'That branch is open in another worktree. Choose another branch.';
    says(refused('worktree', 'add', '--', at('d'), 'main'), open);
    git('worktree', 'add', '-q', at('locked'), 'used');
    git('worktree', 'lock', '--reason', 'private reason', at('locked'));
    says(refused('worktree', 'remove', '--force', '--', at('locked')), 'This worktree is locked. Unlock it before removing it.');
    // Older Git's wording.
    says(new Error("Preparing worktree (checking out 'main')\nfatal: 'main' is already checked out at '/private/repo'"), open);
    says(new Error("fatal: A branch named 'used' already exists."), 'That branch already exists. Choose another name, or switch to Existing branch.');
    says(new Error('Cannot create /private/repo/tree: permission denied'), 'Deck couldn’t create that folder. Choose another folder, or check its permissions.');
    // Near misses stay general.
    for (const other of [
      "fatal: '/private/repo' already exists",
      "fatal: a remote named 'origin' already exists",
      "fatal: cannot lock ref 'refs/heads/x': Unable to create '/private/repo/.git/refs/heads/x.lock': File exists.",
      'fatal: cannot move a locked working tree',
      'hook said: a branch named x already exists',
    ]) says(new Error(other), GENERIC, { newBranch: true });
  } finally { rmSync(temp, { recursive: true, force: true }); }
});

test('Mount is first, mounted checkout is labeled and cannot be removed or pruned', () => {
  const html = render(React.createElement(WorktreeRow, { item: row(), busy: false, confirm: false, mounted: true, onMount() {}, onOpen() {}, onCopy() {}, onRemove() {}, onPrune() {}, onCancel() {} }));
  assert.match(html, />Mounted</);
  assert.match(html, /disabled=""[^>]*>✓ Mounted</);
  assert.match(html, /disabled=""[^>]*>Remove</);
  assert.match(html, /disabled=""[^>]*>Prune</);
});

test('busy chat queues Mount while missing worktrees cannot mount', () => {
  const props = { busy: false, confirm: false, busyTurn: true, onMount() {}, onOpen() {}, onCopy() {}, onRemove() {}, onCancel() {} };
  const html = render(React.createElement(WorktreeRow, { ...props, item: row() }));
  assert.match(html, /Mount after this turn/);
  assert.ok(html.indexOf('Mount after this turn') < html.indexOf('Open folder'));
  const missing = render(React.createElement(WorktreeRow, { ...props, item: row({ prunable: true }) }));
  assert.doesNotMatch(missing, /Mount after this turn|>Mount</);
});

test('New worktree goes beside the main checkout, also from a thread in another worktree', () => {
  const main = row({ path: '/Users/you/Downloads/apex-deck', main: true });
  const other = row({ path: '/Users/you/Downloads/apex-deck-worktrees/windows-desktop-parity', branch: 'feat/windows-desktop-parity' });
  // The Mac lists from the thread's worktree, so its root is that worktree, not the project.
  assert.equal(worktreeHome({ root: other.path, items: [main, other] }, other.path), '/Users/you/Downloads/apex-deck');
  assert.equal(worktreeHome({ root: '/Users/you/Downloads/apex-deck', items: [] }, '/Users/you/Downloads/apex-deck/crates'), '/Users/you/Downloads/apex-deck');
  assert.equal(worktreeHome(null, '/repo'), '/repo');
});
