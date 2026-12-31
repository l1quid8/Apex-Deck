import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import React from 'react';
import { sendblueLineNote } from '../src/personalAssistant.ts';
import { renderToStaticMarkup } from 'react-dom/server';
const require = createRequire(import.meta.url); const { transform } = require('sucrase');

/** One page with stand-in kit parts, so its own decisions are what is tested. */
function load(file, names, scope) {
  const source = fs.readFileSync(new URL(`../src/alfred/parts/${file}`, import.meta.url), 'utf8');
  const code = transform(source.replace(/^import .*;\n/gm, '').replace(/^export (default )?/gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'automatic', production: true, disableESTransforms: true }).code.replace(/^import .*$/gm, '').replace(/\b_jsx(s?)\b/g, 'jsx$1').replace(/\b_Fragment\b/g, 'Fragment');
  const all = { ...require('react/jsx-runtime'), sendblueLineNote, ...scope };
  return new Function(...Object.keys(all), `${code};return {${names}};`)(...Object.values(all));
}
const nodes = (tree) => { const out = []; const walk = (n) => { if (Array.isArray(n)) return n.forEach(walk); if (!n || typeof n !== 'object') return; out.push(n); walk(n.props?.children); }; walk(tree); return out; };

test('texting is only shown as on when the service says it is connected and healthy', () => {
  const { textingState } = load('Connections.tsx', 'textingState', {});
  const ok = { configured: true, enabled: true, connected: true };
  assert.equal(textingState(ok), 'on');
  assert.equal(textingState({ ...ok, enabled: false }), 'off');
  assert.equal(textingState({ ...ok, configured: false }), 'off');
  assert.equal(textingState({ ...ok, connected: false }), 'problem');
  assert.equal(textingState({ ...ok, lastError: 'no' }), 'problem');
  assert.equal(textingState({ ...ok, lineWarning: 'Another copy is listening.' }), 'problem');
  assert.equal(textingState({ ...ok, lineWarning: null }), 'on');
});

test('Connections explains the limits when an older and an updated host share a line', () => {
  // Older hosts never register and omit lineWarning. The newer host sees no peer lock.
  const stable = { configured: true, connected: true, enabled: true, pollingHere: true, sendblueNumber: '+15551234567' };
  const dev = { ...stable, lineWarning: null };
  let status = dev;
  const { Connections } = load('Connections.tsx', 'Connections', {
    useState: initial => [initial === undefined ? status : initial, () => {}],
    useRef: current => ({current}), useCallback: fn => fn, useEffect() {},
    useAlfred: () => ({ lane: { sendblue() {} }, record: {hostId:'home'}, machineName:'Studio' }),
    Group:'group', LinkRow:'link-row', Status:'status', GitBranch:'git', Globe:'globe', Laptop:'laptop', MessageSquare:'message', TITLE:{imessage:'iMessage'},
  });
  const row = () => nodes(Connections()).find(n => n.props.label === 'iMessage').props;
  assert.match(row().note, /Older copies.*reply.*warning/);
  assert.equal(row().value.props.state, 'on');
  status = stable;
  assert.match(row().note, /can’t check for other copies/);
  status = { ...dev, pollingHere: false };
  assert.equal(row().note, undefined);
  status = { ...dev, lineWarning: 'Another copy is listening.' };
  assert.equal(row().note, undefined);
  assert.equal(row().value.props.state, 'problem');
});

test('Connections follows texting enabled elsewhere even when initially unconfigured or off', async () => {
  let status = { configured: false, connected: true, enabled: false }, timer;
  const effects = [], updates = [];
  const lane = { sendblue: async () => status };
  const { Connections, textingState } = load('Connections.tsx', 'Connections, textingState', {
    useState: value => [value, next => updates.push(next)], useRef: current => ({current}), useCallback: fn => fn,
    useEffect: effect => effects.push(effect), useAlfred: () => ({ lane, record: {hostId:'home'}, machineName:'Studio' }),
    setTimeout: (fn, ms) => { assert.equal(ms, 5000); timer = () => { timer = undefined; return fn(); }; return 1; },
    clearTimeout: () => { timer = undefined; },
    Group:'group', LinkRow:'link-row', Status:'status', GitBranch:'git', Globe:'globe', Laptop:'laptop', MessageSquare:'message', TITLE:{},
  });
  Connections();
  const close = effects.at(-1)();
  await Promise.resolve();
  status = { ...status, configured: true };
  await timer();
  status = { ...status, enabled: true, lineWarning: 'Another copy is listening.' };
  await timer();
  status = { ...status, lineWarning: null };
  await timer();
  assert.deepEqual(updates.map(textingState), ['off', 'off', 'problem', 'on']);
  assert.equal(typeof timer, 'function');
  close();
  assert.equal(timer, undefined);
});

test('iMessage warns about duplicate replies without hiding delivery issues or switching texting off', () => {
  const status = { configured: true, enabled: true, connected: true, pollingHere: true, notices: 'off', undelivered: 0,
    lineWarning: 'Another copy is listening.', deliveryFailure: 'Delivery failed.' };
  const { IMessage } = load('IMessage.tsx', 'IMessage', {
    useState: initial => [initial === null ? status : initial, () => {}], useRef: current => ({ current }), useEffect() {},
    useAlfred: () => ({ lane: { sendblue() {}, configureSendblue() {}, saveKey() {} }, record: {}, name: 'Alfred', machineName: 'Studio' }),
    Group:'group', Row:'row', Status:'status', Switch:'switch', Segments:'segments', Button:'button', Field:'field', Note:'note', Confirm:'confirm',
  });
  const render = () => nodes(IMessage());
  const alerts = tree => tree.filter(n => n.props?.role === 'alert').map(n => n.props.children.props.note);
  const tree = render();
  assert.deepEqual(alerts(tree), [status.lineWarning, status.deliveryFailure]);
  assert.equal(tree.find(n => n.type === 'switch').props.on, true);
  status.lineWarning = null;
  assert.deepEqual(alerts(render()), [status.deliveryFailure]);
  const notes = () => render().filter(n => n.type === 'group').map(n => n.props.note).join(' ');
  assert.match(notes(), /Older copies.*reply.*warning/);
  delete status.lineWarning;
  assert.match(notes(), /can’t check for other copies/);
  status.enabled = false;
  assert.doesNotMatch(notes(), /other copies|Older copies/);
});

test('the GitHub token is trimmed, saved, and cleared only when the save worked', async () => {
  for (const works of [true, false]) {
    const state = []; let at = 0; const saved = []; let done = 0;
    const useState = (initial) => { const i = at++; if (!(i in state)) state[i] = initial; return [state[i], (value) => { state[i] = value; }]; };
    const lane = { saveKey: async (...args) => { saved.push(args); if (!works) throw new Error('refused'); } };
    const run = async (work) => { try { await work(); return true; } catch { return false; } };
    const { TokenForm } = load('GitHub.tsx', 'TokenForm', { useState, useRef: () => ({ current: null }), useEffect: () => {}, useAlfred: () => ({ lane, run, offline: false }), Button: 'x-button', Field: 'x-field' });
    const render = () => { at = 0; return TokenForm({ text: 'saved', onSaved: () => done++ }); };
    nodes(render()).find((n) => n.type === 'input').props.onChange({ target: { value: '  example-token  ' } });
    const input = nodes(render()).find((n) => n.type === 'input');
    assert.equal(input.props.type, 'password');
    await render().props.onSubmit({ preventDefault() {} });
    assert.deepEqual(saved, [['GITHUB_TOKEN', 'example-token']]);
    assert.equal(state[0], works ? '' : '  example-token  ');
    assert.equal(done, works ? 1 : 0);
  }
});

test('a phone gets no key boxes, because it cannot save keys', () => {
  const scope = {
    useState: React.useState, useRef: React.useRef, useEffect: React.useEffect,
    useAlfred: () => ({ lane: { saveKey() {}, removeKey() {} }, record: { privacy: {} }, name: 'Max', phone: true, offline: false, run() {}, machineName: 'Studio' }),
    useConnectors: () => ({ list: [], on: () => false, reload() {} }),
    Group: ({ children }) => children, Row: ({ label, children, note }) => React.createElement('div', null, label, note, children),
    Status: ({ children }) => children, Note: ({ children }) => React.createElement('p', null, children), Field: ({ children }) => children, Button: 'button', Confirm: 'div', Failed: 'div', Paused: 'div', Unknown: 'span',
  };
  for (const file of ['GitHub.tsx', 'Google.tsx']) {
    const { Page } = load(file, `Page:${file.replace('.tsx', '')}`, scope);
    const html = renderToStaticMarkup(React.createElement(Page));
    assert.match(html, /Not connected/);
    assert.match(html, /on your computer/);
    assert.doesNotMatch(html, /<input/);
  }
});

test('Connections identifies the home computer without a separate machine link', () => {
  for (const [localHostId, machines, expected] of [['home', [], 'on'], ['other', [], 'off'], ['other', [{hostId:'other'}], 'on']]) {
    const { Connections } = load('Connections.tsx', 'Connections', {
      useState: initial => [initial, () => {}], useRef: current => ({current}), useEffect() {}, useCallback: fn => fn,
      useAlfred: () => ({ lane: {localHostId}, record: {hostId:'home', machines}, machineName:'Studio' }),
      Group:'group', LinkRow:'link-row', Status:'status', GitBranch:'git', Globe:'globe', Laptop:'laptop', TITLE:{},
    });
    const row = nodes(Connections()).find(n => n.props.label === 'Studio');
    assert.equal(row.props.value.props.state, expected);
  }
});

test('only schedules can be cancelled, including paused and unconfirmed ones', () => {
  const cancelled = [];
  const lane = { cancelSchedule: id => cancelled.push(id), setWatch() {} };
  const record = { schedules: ['paused','pending','old'].map(id => ({ id, goal:id, status:id === 'old' ? 'cancelled' : 'proposed' })) };
  const { Watches } = load('../home/Pages.tsx', 'Watches', {
    useState: initial => [initial, () => {}], useRef: current => ({current}),
    useAlfred: () => ({lane, record, run: async fn => fn()}),
    Button:'button', Switch:'switch', Group:'group', Row:'row', Note:'note',
  });
  const watches = ['active','paused','watch'].map(id => ({id, title:id, on:id !== 'paused', repeats:id !== 'watch'}));
  const rows = nodes(Watches({home:{watches}, refresh() {}}));
  for (const button of rows.filter(n => n.type === 'button')) button.props.onClick();
  assert.deepEqual(cancelled, ['active','paused','pending']);
  assert.equal(rows.filter(n => n.type === 'switch').length, 3);
});

test('Connections only advertises available readers and keeps local sandbox mail separate', () => {
  for (const localOnly of [true, false]) {
    const list = [{ kind: 'document', connected: true }, { kind: 'sandbox', connected: true }];
    const { Connections } = load('Connections.tsx', 'Connections', {
      useState: initial => [initial && typeof initial === 'object' ? { list } : initial, () => {}],
      useRef: current => ({ current }), useEffect() {}, useCallback: fn => fn,
      useAlfred: () => ({ lane: {}, record: { hostId: 'owner', privacy: { localOnly } }, machineName: 'Owner' }),
      Group: 'group', Row: 'row', LinkRow: 'link-row', Status: 'status', GitBranch: 'git', Globe: 'globe', Laptop: 'laptop', TITLE: {},
    });
    const rows = nodes(Connections()).filter(n => n.type === 'row');
    assert.equal(rows.length, 2);
    const doc = rows.find(n => n.props.label === 'Document reader');
    assert.match(doc.props.note, localOnly ? /Paused/ : /text after approval/);
    assert.match(rows.find(n => n.props.label === 'Sandbox mail').props.note, /No external email/);
  }
});
