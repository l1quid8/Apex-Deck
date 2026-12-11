import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
import * as tools from '../src/extensionsConfig.ts';

const source = fs.readFileSync(new URL('../src/ExtensionsToolsSettings.tsx', import.meta.url), 'utf8');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace('export function ExtensionsToolsSettings', 'function ExtensionsToolsSettings'), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const names = ['CLAUDE_CONFIG', 'CLAUDE_SKILLS', 'CODEX_CONFIG', 'CODEX_SKILLS', 'EMPTY_DRAFT', 'claudeServers', 'codexServers', 'skillNameFromPath', 'withClaudeServer', 'withCodexServer', 'withoutClaudeServer', 'withoutCodexServer'];

function harness() {
  const states = [], effects = []; let cursor = 0;
  const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children }) };
  const hooks = {
    useState(initial) { const i = cursor++; if (!(i in states)) states[i] = typeof initial === 'function' ? initial() : initial; return [states[i], (value) => { states[i] = typeof value === 'function' ? value(states[i]) : value; }]; },
    useRef(initial) { const i = cursor++; return states[i] ??= { current: initial }; },
    useMemo(fn, deps) { const i = cursor++; const old = states[i]; if (!old || deps.some((d, j) => d !== old.deps[j])) states[i] = { value: fn(), deps }; return states[i].value; },
    useCallback(fn, deps) { return hooks.useMemo(() => fn, deps); },
    useEffect(fn, deps) { const i = cursor++; const old = effects[i]; if (!old || deps.some((d, j) => d !== old.deps[j])) effects[i] = { fn, deps, changed: true, cleanup: old?.cleanup }; },
  };
  const built = new Function('React', 'useState', 'useEffect', 'useMemo', 'useCallback', 'useRef', 'ConfirmDialog', ...names, `${compiled};return { ExtensionsToolsSettings, LocalExtensions };`)(React, hooks.useState, hooks.useEffect, hooks.useMemo, hooks.useCallback, hooks.useRef, () => null, ...names.map((name) => tools[name]));
  return { build: built.ExtensionsToolsSettings, render(backend) { cursor = 0; const tree = built.LocalExtensions({ backend }); for (const e of effects) if (e?.changed) { e.changed = false; e.cleanup?.(); e.cleanup = e.fn(); } return tree; } };
}

const tick = () => new Promise((r) => setTimeout(r, 0));
function find(node, test) {
  if (!node || typeof node !== 'object') return null;
  if (Array.isArray(node)) { for (const child of node) { const hit = find(child, test); if (hit) return hit; } return null; }
  if (test(node)) return node;
  return find(node.children, test);
}
const text = (node) => node == null ? '' : typeof node !== 'object' ? String(node) : Array.isArray(node) ? node.map(text).join('') : (node.children ?? []).map(text).join('');
const button = (tree, label) => find(tree, (n) => n.type === 'button' && text(n) === label);
const labelInput = (tree, label) => find(find(tree, (n) => n.type === 'label' && text(n).startsWith(label)), (n) => n.type === 'input');

function backend(files = {}) {
  const calls = [];
  let versions = 0;
  return {
    calls, demo: false, host: { id: 'local' },
    pickFolder: async () => '/Users/x/skills/brainstorming',
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'mod_env_get') return '/Users/x';
      if (cmd === 'file_read') {
        const held = files[args.path];
        if (held === undefined) throw Error('no such file');
        return { kind: 'text', text: held, size: held.length, truncated: false, version: 'v1', editable: true };
      }
      if (cmd === 'file_write') {
        if (args.expected !== undefined && args.expected !== 'v1') throw Error('changed-on-disk');
        files[args.path] = args.text; versions += 1;
        return `v${versions}`;
      }
      if (cmd === 'file_create') return `${args.parent}/${args.name}`;
      if (cmd === 'folder_list') return { folders: [] };
      if (cmd === 'paths_exist') return [false];
      if (cmd === 'file_trash') return null;
      if (cmd === 'mod_process_run') return { exit_code: 0, stdout: '', stderr: '' };
      throw Error(`Unexpected command ${cmd}`);
    },
  };
}

const CONFIG = '/Users/x/.claude.json';
const TOML = '/Users/x/.codex/config.toml';

test('the panel only edits the local machine', () => {
  const h = harness();
  const remote = { demo: false, host: { id: 'somewhere' }, call: async () => { throw Error('should not be called'); } };
  assert.match(text(h.build({ backend: remote })), /Only the local host owner/);
});

test('a server added here is written into ~/.claude.json and only into a copy of the old file first', async () => {
  const files = { [CONFIG]: '{\n  "projects": {}\n}\n' };
  const b = backend(files);
  const h = harness();
  let tree = h.render(b);
  await tick(); tree = h.render(b); await tick(); tree = h.render(b);
  assert.match(text(tree), /None configured\./);

  labelInput(tree, 'Name').props.onChange({ target: { value: 'probe' } });
  tree = h.render(b);
  labelInput(tree, 'Address').props.onChange({ target: { value: 'https://example.com/mcp' } });
  tree = h.render(b);
  button(tree, 'Add server').props.onClick();
  await tick(); tree = h.render(b);

  const writes = b.calls.filter(([cmd]) => cmd === 'file_write');
  const backupWrite = writes.find(([, args]) => args.path.includes('.apex-'));
  assert.ok(backupWrite, 'the old file is kept beside itself');
  assert.equal(backupWrite[1].text, '{\n  "projects": {}\n}\n');
  const configWrite = writes.find(([, args]) => args.path === CONFIG);
  assert.equal(configWrite[1].expected, 'v1');
  assert.deepEqual(JSON.parse(configWrite[1].text).mcpServers, { probe: { type: 'http', url: 'https://example.com/mcp' } });
  assert.match(text(tree), /Added probe to Claude Code/);
});

test('a server is only taken out once the question is answered', async () => {
  const files = { [CONFIG]: JSON.stringify({ mcpServers: { probe: { type: 'http', url: 'https://example.com/mcp' } }, projects: { '/work': {} } }, null, 2) };
  const b = backend(files);
  const h = harness();
  let tree = h.render(b);
  await tick(); tree = h.render(b); await tick(); tree = h.render(b);
  find(tree, (n) => n.type === 'button' && text(n) === 'Remove').props.onClick();
  tree = h.render(b);
  const dialog = find(tree, (n) => n.props?.question);
  assert.ok(dialog, 'removing asks first');
  assert.equal(b.calls.filter(([cmd]) => cmd === 'file_write').length, 0, 'nothing is written before the question is answered');
  dialog.props.question.onConfirm();
  await tick(); h.render(b); await tick(); h.render(b);
  const written = b.calls.filter(([cmd]) => cmd === 'file_write').find(([, args]) => args.path === CONFIG);
  assert.deepEqual(JSON.parse(written[1].text), { mcpServers: {}, projects: { '/work': {} } });
});

test('a copy of the old file that cannot be written stops the change', async () => {
  const files = { [CONFIG]: '{\n  "projects": {}\n}\n' };
  const b = backend(files);
  const writing = b.call;
  b.call = async (cmd, args) => {
    if (cmd === 'file_write' && String(args.path).includes('.apex-')) throw Error('read-only');
    return writing(cmd, args);
  };
  const h = harness();
  let tree = h.render(b);
  await tick(); tree = h.render(b); await tick(); tree = h.render(b);

  labelInput(tree, 'Name').props.onChange({ target: { value: 'probe' } });
  tree = h.render(b);
  labelInput(tree, 'Address').props.onChange({ target: { value: 'https://example.com/mcp' } });
  tree = h.render(b);
  button(tree, 'Add server').props.onClick();
  await tick(); tree = h.render(b);

  assert.equal(b.calls.some(([cmd, args]) => cmd === 'file_write' && args.path === CONFIG), false, 'the config is untouched when its old copy is not on disk');
  assert.equal(files[CONFIG], '{\n  "projects": {}\n}\n');
  assert.match(text(tree), /couldn't keep a copy of \/Users\/x\/\.claude\.json, so it wasn't changed/);
});

test('a skill folder is copied into the chosen skills folders', async () => {
  const b = backend({});
  const h = harness();
  let tree = h.render(b);
  await tick(); tree = h.render(b); await tick(); tree = h.render(b);
  find(tree, (n) => n.type === 'button' && text(n) === 'Add a skill folder…').props.onClick();
  await tick(); tree = h.render(b); await tick();
  const copies = b.calls.filter(([cmd]) => cmd === 'mod_process_run');
  assert.deepEqual(copies[0][1].argv, ['cp', '-R', '/Users/x/skills/brainstorming', '/Users/x/.claude/skills/brainstorming']);
  assert.deepEqual(copies[1][1].argv, ['cp', '-R', '/Users/x/skills/brainstorming', '/Users/x/.codex/skills/brainstorming']);
});
