import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url); const { transform } = require('sucrase');

const source = fs.readFileSync(new URL('../src/alfred/parts/Limits.tsx', import.meta.url), 'utf8');
const code = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic', production: true }).code;
const h = (type, props, ...children) => ({ type, props: { ...props, children } });
function load(alfred, state) {
  const exports = {}, deps = { react: { useState: () => [state.value, (next) => { state.value = next; }] }, '../kit.tsx': { Button: 'Button', Confirm: 'Confirm', Group: 'Group', Row: 'Row' }, '../useAlfred.tsx': { ACCESS: { read: 'Read only', ask: 'Ask first', full: 'Full access' }, short: (path) => path, useAlfred: () => alfred } };
  new Function('require', 'exports', 'React', code)((name) => deps[name] ?? {}, exports, { createElement: h, Fragment: 'Fragment' });
  return exports;
}
const nodes = (tree) => { const out = []; const walk = (n) => { if (Array.isArray(n)) return n.forEach(walk); if (!n || typeof n !== 'object') return; out.push(n); walk(n.props?.children); walk(n.props?.actions); }; walk(tree); return out; };
const project = (cwd, tools) => ({ project: { hostId: 'h', workspaceId: cwd, cwd }, tools });

test('only projects that allow less than the access level are listed', () => {
  const { limited } = load({}, {});
  const record = { projects: [project('/a', 'full'), project('/b', 'ask'), project('/c', 'off')] };
  assert.deepEqual(limited(record, 'full').map((item) => item.project.cwd), ['/b', '/c']);
  assert.deepEqual(limited(record, 'ask').map((item) => item.project.cwd), ['/c']);
  assert.deepEqual(limited({}, 'full'), []);
});

test('lifting one limit asks first, and saves the others as they are', () => {
  const saved = [], state = { value: null };
  const record = { projects: [project('/a', 'full'), project('/b', 'ask'), project('/c', 'off')] };
  const page = load({ record, access: 'full', name: 'Max', lane: { configureWorkspace: () => {} }, save: (...args) => { saved.push(args); return Promise.resolve(true); } }, state).default;
  const buttons = () => nodes(page()).filter((n) => n.type === 'Button');
  buttons()[0].props.onClick();
  assert.equal(saved.length, 0);
  assert.equal(state.value, '/b');
  buttons().find((n) => n.props.kind === 'main').props.onClick();
  assert.deepEqual(saved[0][0].projects.map((item) => item.tools), ['full', 'full', 'off']);
  assert.equal(saved[0][2], false);
  assert.equal(state.value, null);
});
