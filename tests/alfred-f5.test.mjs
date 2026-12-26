import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
const require = createRequire(import.meta.url);
const {transform} = require('sucrase');

const Row = 'row', Switch = 'switch', Button = 'button', Group = 'group', Note = 'note', Segments = 'segments';
function load(file, deps, names) {
  const source = fs.readFileSync(new URL(`../src/alfred/parts/${file}`, import.meta.url), 'utf8').replace(/^import .*;\n/gm, '').replace(/^export (default )?/gm, '');
  const code = transform(source, {transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true}).code;
  return new Function('require', ...Object.keys(deps), `${code};return {${names}};`)(require, ...Object.values(deps));
}
const nodes = tree => { const out = []; const walk = n => { if (Array.isArray(n)) return n.forEach(walk); if (!n || typeof n !== 'object') return; out.push(n); walk(n.props?.children); }; walk(tree); return out; };
const find = (tree, type, label) => nodes(tree).find(n => n.type === type && (!label || n.props.label === label));

function setup({quietHours = {start: '23:00', end: '06:00'}, modern = true, timezone = 'Pacific/Chatham'} = {}) {
  const calls = [], said = [];
  const alfred = {
    record: {id: `a${Math.random()}`, quietHours, timezone}, name: 'Max', modern, machineName: 'This Mac', offline: false,
    policy: {attention: 'needed', urgentThroughQuiet: false, brief: {on: true, at: '08:00'}},
    save: (change, text) => calls.push([change.settings, text]), say: text => said.push(text),
  };
  const deps = {Row, Switch, Button, Group, Note, useAlfred: () => alfred, clock: t => t, useState: v => [v, () => {}]};
  const quiet = load('Quiet.tsx', deps, 'Quiet, TimeBox');
  return {alfred, calls, said, ...quiet, ...load('Interruptions.tsx', {...deps, ...quiet}, 'Interruptions')};
}

test('turning quiet hours off and on brings back the same times', () => {
  const h = setup();
  find(h.Quiet(), Switch).props.onChange(false);
  assert.deepEqual(h.calls.at(-1)[0], {quietHours: null});
  h.alfred.record.quietHours = undefined;
  find(h.Quiet(), Switch).props.onChange(true);
  assert.deepEqual(h.calls.at(-1)[0], {quietHours: {start: '23:00', end: '06:00'}});
});

test('a quiet hours end saves the pair and refuses two equal times', () => {
  const h = setup(), [start] = nodes(h.Quiet()).filter(n => n.type === h.TimeBox);
  start.props.onCommit('06:00');
  assert.deepEqual([h.calls, h.said], [[], ['Pick two different times']]);
  start.props.onCommit('21:30');
  assert.deepEqual(h.calls[0][0], {quietHours: {start: '21:30', end: '06:00'}});
});

test('a time box saves on leaving it only when changed', () => {
  const saved = [], draft = next => load('Quiet.tsx', {useAlfred: () => ({offline: false}), useState: v => [v === '08:00' && !draft.seen++ ? next : v, () => {}]}, 'TimeBox').TimeBox({value: '08:00', label: 't', onCommit: t => saved.push(t)});
  draft.seen = 0; draft('08:00').props.onBlur();
  draft.seen = 0; draft('').props.onBlur();
  draft.seen = 0; draft('09:15').props.onBlur();
  assert.deepEqual(saved, ['09:15']);
});

test('an older service blocks policy rows but not quiet hours', () => {
  const h = setup({modern: false}), tree = h.Interruptions();
  assert.equal(find(tree, Switch, 'Let urgent things through').props.disabled, true);
  assert.equal(find(tree, Switch, 'Daily brief').props.disabled, true);
  assert.equal(nodes(tree).find(n => n.type === h.TimeBox).props.disabled, true);
  assert.ok(nodes(tree).some(n => n.type === Group && n.props.note?.startsWith('Update Deck on This Mac')));
  assert.ok(!find(h.Quiet(), Switch).props.disabled);
});

test('the time zone line shows only when it differs, and takes this device\'s', () => {
  const here = Intl.DateTimeFormat().resolvedOptions().timeZone;
  assert.equal(find(setup({timezone: here}).Interruptions(), Button), undefined);
  const h = setup();
  find(h.Interruptions(), Button).props.onClick();
  assert.deepEqual(h.calls[0][0], {timezone: here, utcOffsetMinutes: -new Date().getTimezoneOffset()});
});

test('attention saves the chosen level and nothing when unchanged', () => {
  const h = setup();
  const {Attention} = load('Attention.tsx', {Segments, ATTENTION: [], useAlfred: () => h.alfred}, 'Attention');
  const control = find(Attention(), Segments);
  control.props.onChange('needed');
  control.props.onChange('posted');
  assert.deepEqual(h.calls, [[{policy: {attention: 'posted'}}, 'Max will write to keep you posted']]);
});
