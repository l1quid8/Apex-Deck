import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
const require = createRequire(import.meta.url);
const {transform} = require('sucrase');

/** Just enough React to type, leave the box and see what was saved. */
function setup(budget) {
  const saves = [], slots = [];
  let at = 0;
  const alfred = {record: {budget}, name: 'Max', offline: false, save: async (change, text) => { saves.push([change.settings.budget, text]); }};
  const scope = {Group: 'group', Row: 'row', Switch: 'switch', useAlfred: () => alfred,
    useState: initial => { const i = at++; if (!(i in slots)) slots[i] = initial; return [slots[i], next => { slots[i] = next; }]; }};
  const source = fs.readFileSync(new URL('../src/alfred/parts/Limit.tsx', import.meta.url), 'utf8').replace(/^import .*;\n/gm, '');
  const code = transform(source, {transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true}).code;
  const exports = {};
  new Function('require', 'exports', ...Object.keys(scope), code)(require, exports, ...Object.values(scope));
  const nodes = () => { at = 0; const out = []; const walk = n => { if (Array.isArray(n)) return n.forEach(walk); if (!n || typeof n !== 'object') return; out.push(n); walk(n.props?.children); }; walk(exports.default()); return out; };
  const view = () => { nodes(); return nodes(); }; // a state change made while drawing draws again
  const box = () => view().find(n => n.type === 'input');
  return {...exports, alfred, saves, view, box, type(text) { box().props.onChange({target: {value: text}}); box().props.onBlur(); }};
}

test('typed dollars become the amount the service enforces', () => {
  const {micros, money} = setup({});
  assert.deepEqual(['5', '$2.50', ' .25 ', '0', '', 'five', '-1', '1e3'].map(micros), [5_000_000, 2_500_000, 250_000, 0, null, undefined, undefined, undefined]);
  assert.deepEqual([5_000_000, 2_500_000, 1_234, 0].map(money), ['$5', '$2.50', '$0.001234', '$0']);
});

test('no saved limit shows an empty box and nothing about unknown costs', () => {
  const h = setup({});
  assert.equal(h.box().props.value, '');
  assert.equal(h.view().some(n => n.type === 'switch'), false);
  h.type('');
  assert.deepEqual(h.saves, []);
});

test('a limit saves once on leaving the box, and clearing it removes it', () => {
  const h = setup({unknownCostOk: true, later: 1});
  h.type('4.25');
  assert.deepEqual(h.saves, [[{unknownCostOk: true, later: 1, dailyLimitMicros: 4_250_000}, 'Daily spending limit is $4.25']]);
  h.alfred.record = {budget: {unknownCostOk: true, dailyLimitMicros: 4_250_000}};
  assert.equal(h.box().props.value, '4.25');
  h.type('4.250');
  assert.equal(h.saves.length, 1, 'the same amount is not a change');
  h.type(' ');
  assert.deepEqual(h.saves[1], [{unknownCostOk: true, dailyLimitMicros: undefined}, 'No daily spending limit']);
});

test('something that is not an amount is said, never saved', () => {
  const h = setup({dailyLimitMicros: 5_000_000});
  h.type('lots');
  assert.deepEqual(h.saves, []);
  assert.ok(h.view().some(n => n.props.role === 'alert'));
  assert.equal(h.box().props['aria-invalid'], true);
});

test('allowing unknown costs keeps the limit', () => {
  const h = setup({dailyLimitMicros: 5_000_000, unknownCostOk: false});
  h.view().find(n => n.type === 'switch').props.onChange(true);
  assert.deepEqual(h.saves[0][0], {dailyLimitMicros: 5_000_000, unknownCostOk: true});
});

test('the limit is on the one Advanced page that the computer and the phone share', () => {
  const read = file => fs.readFileSync(new URL(`../src/alfred/${file}`, import.meta.url), 'utf8');
  assert.match(read('parts/Advanced.tsx'), /<Limit \/>/);
  assert.match(read('AlfredSettings.tsx'), /advanced: lazy\(\(\) => import\("\.\/parts\/Advanced\.tsx"\)\)/);
  assert.match(read('AlfredSettings.tsx'), /AlfredSettingsPhone/);
});
