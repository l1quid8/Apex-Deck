import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const { transform } = createRequire(import.meta.url)('sucrase');
const code = transform(fs.readFileSync(new URL('../src/alfred/parts/Identity.tsx', import.meta.url), 'utf8').replace(/^import[\s\S]*?;\n/gm, '').replace(/^export (default )?/gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }), Fragment: 'f' };
const find = (n, p) => n && typeof n === 'object' ? (p(n) ? n : n.children?.map(c => find(c, p)).find(Boolean)) : undefined;

/** Mounts the real part with a box that holds `typed`, then leaves it. */
function leave(typed, { offline = false } = {}) {
  const saves = [], said = [], drafts = [];
  const useState = () => [typed, v => drafts.push(v)];
  const Identity = new Function('React', 'useState', 'useRef', 'useEffect', 'useLayoutEffect', 'useMemo', 'useAlfred', 'assistantAppearance', 'createAssistantAvatarApi', 'Avatar', 'Camera', `${code};return Identity;`)(
    React, useState, initial => ({ current: initial }), () => {}, () => {}, fn => fn(),
    () => ({ record: { id: 'a', hostId: 'h', name: 'Max' }, lane: {}, backend: {}, offline, go() {}, say: text => said.push(text), save: change => saves.push(change) }),
    () => ({ seed: 's', color: '#123456', kind: 'pixel' }), () => undefined, () => null, () => null);
  find(Identity(), n => n.type === 'textarea').props.onBlur();
  return { saves, said, drafts };
}

test('a new name is trimmed and saved once', () => {
  assert.deepEqual(leave('  Nova ').saves, [{ settings: { name: 'Nova' } }]);
});
test('an unchanged or offline name is not saved', () => {
  assert.deepEqual(leave(' Max ').saves, []);
  const off = leave('Nova', { offline: true });
  assert.deepEqual(off.saves, []);
  assert.deepEqual(off.drafts, ['Max']);
});
test('a name the service would refuse is explained and the old one comes back', () => {
  for (const bad of ['   ', 'x'.repeat(65), 'a\tb']) {
    const result = leave(bad);
    assert.deepEqual(result.saves, []);
    assert.equal(result.said.length, 1);
    assert.deepEqual(result.drafts, ['Max']);
  }
  assert.equal(leave('🦉'.repeat(64)).saves.length, 1);
});
