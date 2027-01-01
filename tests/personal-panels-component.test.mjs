import { desktopActionLimits } from '../src/alfred/desktopActions.ts';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { CLASS_LABEL, MODE_LABEL, TASK_STATUS, sendblueLineNote } from '../src/personalAssistant.ts';
import { LOCAL_HOST_NAME, LOCAL_HOST_REFERENCE } from '../src/hostFacts.ts';
import { taskStatusLabel } from '../src/assistantTaskModel.ts';

const require = createRequire(import.meta.url);
const { transform } = require('sucrase');
const source = fs.readFileSync(new URL('../src/PersonalPanels.tsx', import.meta.url), 'utf8');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }) };
const textOf = node => typeof node === 'string' || typeof node === 'number' ? String(node) : node?.children?.map(textOf).join('') ?? '';
const find = (node, predicate) => !node || typeof node !== 'object' ? null : predicate(node) ? node : node.children?.map(child => find(child, predicate)).find(Boolean) ?? null;
const findAll = (node, predicate, out = []) => { if (!node || typeof node !== 'object') return out; if (predicate(node)) out.push(node); node.children?.forEach(child => findAll(child, predicate, out)); return out; };
const button = (tree, label) => find(tree, node => node.type === 'button' && textOf(node) === label);
const settle = () => new Promise(resolve => setImmediate(resolve));
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };

const now = Date.now();
const record = {
  id: 'pa-1', hostId: 'vps-1', name: 'Assistant', style: 'Brief', timezone: 'Europe/London', allowedFolders: [], revision: 7, messages: [],
  modes: { read: 'auto', write: 'ask', send: 'handOff', spend: 'ask' },
  budget: { unknownCostOk: false }, privacy: { localOnly: false, allowedEndpoints: [] }, contextBudgetChars: 8000,
  tasks: [
    { id: 't1', goal: 'Check the invoice inbox', completionCriteria: [], targetHost: 'vps-1', status: 'waiting', wait: { kind: 'timer', at: now + 3600000 }, receipts: [], lastUpdate: 'Waiting for its next run', updatedAt: now - 1000, runsDone: 2 },
    { id: 't2', goal: 'Draft the vendor reply', completionCriteria: [], targetHost: 'vps-1', status: 'needsYou', receipts: [{ opId: 'o1', phase: 'verified', outputExcerpt: 'Draft ready for review', rerunAfterRestart: false, startedAt: now - 5000 }], updatedAt: now },
  ],
  schedules: [
    { id: 's1', goal: 'Summarize the inbox', argv: [], everyMs: 30 * 60000, status: 'active', createdAt: now, nextAt: now + 60000, runs: 3 },
    { id: 's2', goal: 'Old job', argv: [], dailyAt: '08:00', status: 'cancelled', createdAt: now, runs: 0 },
  ],
  facts: [
    { id: 'f1', text: 'Prefers morning meetings', kind: 'preference', explicit: true, confidence: 100, source: {}, createdAt: now },
    { id: 'f2', text: 'Office is in Leeds', kind: 'fact', explicit: false, confidence: 60, source: {}, createdAt: now, supersededBy: 'f1' },
  ],
  rules: [{ id: 'r1', text: 'Ask before emailing clients', class: 'send', mode: 'handOff', createdAt: now }],
  costs: [
    { at: now, purpose: 'reply', kind: 'text', source: 'reported', micros: 12300, bytesOut: 2048, endpoint: 'venice' },
    { at: now, purpose: 'helper', kind: 'text', source: 'estimated', micros: 10000, bytesOut: 1024, endpoint: 'venice' },
    { at: now, purpose: 'check', kind: 'text', source: 'unknown', bytesOut: 512, endpoint: 'local' },
  ],
  notices: [],
};

function fakeLane(overrides = {}) {
  const calls = [];
  const spy = (name) => async (...args) => { calls.push([name, ...args]); };
  const lane = {
    name: 'Assistant', hostName: 'VPS', assistant: structuredClone(record), offline: false,
    send: spy('send'), decide: spy('decide'), cancel: spy('cancel'),
    configure: spy('configure'), cancelSchedule: spy('cancelSchedule'), removeRule: spy('removeRule'),
    addRule: spy('addRule'), remember: spy('remember'), correctFact: spy('correctFact'),
    forgetFact: spy('forgetFact'), seeNotices: spy('seeNotices'),
    ...overrides,
  };
  return { lane, calls };
}

function mount(props) {
  const states = [];
  let cursor = 0;
  const useState = (initial) => {
    const i = cursor++;
    if (!(i in states)) states[i] = initial;
    return [states[i], value => { states[i] = typeof value === 'function' ? value(states[i]) : value; }];
  };
  const useEffect = (effect) => { cursor++; effect(); };
  const useRef = initial => { const i = cursor++; return states[i] ??= { current: initial }; };
  const component = new Function('React', 'useState', 'useEffect', 'useRef', 'useId', 'PersonalBrowser', 'ProjectMemoryPanel', 'AssistantPermissions', 'TASK_STATUS', 'CLASS_LABEL', 'MODE_LABEL', 'sendblueLineNote', 'LOCAL_HOST_NAME', 'LOCAL_HOST_REFERENCE', 'taskStatusLabel', 'DocumentReader', `${compiled}\nreturn PersonalPanels;`)(React, useState, useEffect, useRef, () => 'panel', () => null, () => null, () => null, TASK_STATUS, CLASS_LABEL, MODE_LABEL, sendblueLineNote, LOCAL_HOST_NAME, LOCAL_HOST_REFERENCE, taskStatusLabel, 'document-reader');
  return { render() { cursor = 0; return component({ onClose() {}, ...props }); } };
}

test('activity lists the waiting reason and the Stop task button cancels that task', async () => {
  const { lane, calls } = fakeLane();
  const h = mount({ lane });
  let tree = h.render();
  const waiting = textOf(tree);
  assert.match(waiting, /Next run at \d\d:\d\d/);
  assert.ok(find(tree, node => node.props?.['data-status'] === 'waiting'), 'status chip carries data-status');
  const row = findAll(tree, node => node.props?.className === 'personal-panels-row').find(node => textOf(node).includes('Check the invoice inbox'));
  button(row, 'Stop task').props.onClick();
  await settle();
  assert.deepEqual(calls, [['cancel', 't1']]);
});

test('the activity row expands to show the latest receipt output', () => {
  const { lane } = fakeLane();
  const h = mount({ lane });
  let tree = h.render();
  const goal = find(tree, node => node.type === 'button' && textOf(node).includes('Draft the vendor reply'));
  goal.props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /Draft ready for review/);
});

test('scheduled lists live schedules only and Cancel schedule calls cancelSchedule', async () => {
  const { lane, calls } = fakeLane();
  const h = mount({ lane, initial: 'scheduled' });
  const tree = h.render();
  assert.match(textOf(tree), /Every 30 min/);
  assert.doesNotMatch(textOf(tree), /Old job/);
  button(tree, 'Cancel schedule').props.onClick();
  await settle();
  assert.deepEqual(calls, [['cancelSchedule', 's1']]);
});

test('memory hides the superseded fact from the main list and Forget calls forgetFact after confirm', async () => {
  const { lane, calls } = fakeLane();
  const savedWindow = globalThis.window;
  globalThis.window = { confirm: () => true };
  try {
    const h = mount({ lane });
    let tree = h.render();
    const tab = find(tree, node => node.props?.role === 'tab' && textOf(node) === 'Memory');
    tab.props.onClick();
    tree = h.render();
    assert.match(textOf(tree), /Private assistant memory/);
    assert.match(textOf(tree), /f1.*revision 7/);
    const rows = findAll(tree, node => node.props?.className === 'personal-panels-row');
    assert.ok(rows.some(row => textOf(row).includes('Prefers morning meetings')));
    assert.ok(!rows.some(row => textOf(row).includes('Office is in Leeds')), 'superseded fact is not in the main list');
    const older = find(tree, node => node.type === 'details');
    assert.match(textOf(older), /Office is in Leeds/);
    assert.match(textOf(tree), /You said/);
    const forget = rows.find(row => textOf(row).includes('Prefers morning meetings'));
    button(forget, 'Forget').props.onClick();
    await settle();
    assert.deepEqual(calls, [['forgetFact', 'f1']]);
  } finally {
    globalThis.window = savedWindow;
  }
});

test('costs show the unknown-cost count without adding it as $0', () => {
  const { lane } = fakeLane();
  const h = mount({ lane, initial: 'costs' });
  const tree = h.render();
  const text = textOf(tree);
  assert.match(text, /\$0\.0123/);
  assert.match(text, /est\. \$0\.01/);
  assert.match(text, /1 reply with unknown cost/);
  assert.match(text, /Sent to model providers: 3\.5 KB/);
  assert.ok(findAll(tree, node => node.type === 'td' && textOf(node) === 'unknown').length === 1);
});

test('changing a rule class mode calls configure with the full modes map', async () => {
  const { lane, calls } = fakeLane();
  const h = mount({ lane, initial: 'rules' });
  const tree = h.render();
  const select = find(tree, node => node.type === 'select' && node.props['aria-label'] === CLASS_LABEL.send);
  select.props.onChange({ target: { value: 'ask' } });
  await settle();
  assert.deepEqual(calls, [['configure', { modes: { read: 'auto', write: 'ask', send: 'ask', spend: 'ask' } }]]);
});

test('a failed mutation shows its message in the alert line', async () => {
  const { lane } = fakeLane({ cancel: async () => { throw new Error('Host refused the stop'); } });
  const h = mount({ lane });
  let tree = h.render();
  const row = findAll(tree, node => node.props?.className === 'personal-panels-row').find(node => textOf(node).includes('Check the invoice inbox'));
  button(row, 'Stop task').props.onClick();
  await settle();
  tree = h.render();
  const alert = find(tree, node => node.props?.role === 'alert');
  assert.match(textOf(alert), /Host refused the stop/);
});

test('private-memory drafts stay with their owner and a late save cannot clear another assistant draft', async () => {
  const saving = deferred(), f = fakeLane({ remember: () => saving.promise }), props = { lane: f.lane, initial: 'memory' }, h = mount(props);
  let tree = h.render(); find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.onChange({ target: { value: 'Alpha private draft' } }); tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  props.lane = fakeLane({ assistant: { ...structuredClone(record), hostId: 'beta', name: 'Beta' } }).lane;
  tree = h.render(); assert.equal(find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.value, '');
  find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.onChange({ target: { value: 'Beta private draft' } });
  saving.resolve(); await settle(); tree = h.render();
  assert.equal(find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.value, 'Beta private draft');
});

test('a private correction uses the lane revision captured when editing began', async () => {
  const calls = [], old = fakeLane({ correctFact: async (...args) => calls.push(['revision-7', ...args]) });
  const props = { lane: old.lane, initial: 'memory' }, h = mount(props); let tree = h.render();
  button(tree, 'Correct').props.onClick(); tree = h.render();
  find(tree, node => node.props?.['aria-label'] === 'Corrected fact').props.onChange({ target: { value: 'Retained revision draft' } });
  props.lane = { ...old.lane, assistant: { ...old.lane.assistant, revision: 8 }, correctFact: async (...args) => calls.push(['revision-8', ...args]) };
  tree = h.render(); button(tree, 'Save').props.onClick(); await settle();
  assert.deepEqual(calls, [['revision-7', 'f1', 'Retained revision draft']]);
});

test('a late private-memory error cannot appear under another selected assistant', async () => {
  const saving = deferred(), old = fakeLane({ remember: () => saving.promise }), props = { lane: old.lane, initial: 'memory' }, h = mount(props);
  let tree = h.render(); find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.onChange({ target: { value: 'Alpha preference' } }); tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  props.lane = fakeLane({ assistant: { ...structuredClone(record), hostId: 'beta', name: 'Beta' } }).lane; h.render();
  saving.reject(new Error('Alpha-only private error')); await settle(); tree = h.render();
  assert.doesNotMatch(textOf(tree), /Alpha-only private error/);
});

test('embedded memory selects one notebook and searching filters only personal notes', () => {
  const { lane } = fakeLane();
  lane.assistant.projects = [{ project: { hostId: 'alpha', workspaceId: 'repo', cwd: '/repo/apex-deck' }, tools: 'off' }];
  const h = mount({ lane, embedded: true, initial: 'memory' });
  let tree = h.render();
  assert.ok(find(tree, node => node.props?.['aria-label'] === 'Memory notebook'));
  assert.equal(findAll(tree, node => typeof node.type === 'function').length, 0, 'private notebook does not mount or read shared project memory');
  assert.match(textOf(tree), /Prefers morning meetings/);
  const search = find(tree, node => node.props?.['aria-label'] === 'Search notes');
  search.props.onChange({ target: { value: 'missing' } });
  tree = h.render();
  assert.doesNotMatch(textOf(tree), /Prefers morning meetings/);
  assert.match(textOf(tree), /No notes match your search/);
  find(tree, node => node.props?.['aria-label'] === 'Memory notebook').props.onChange({ target: { value: JSON.stringify(['alpha', 'repo', '/repo/apex-deck']) } });
  tree = h.render();
  assert.doesNotMatch(textOf(tree), /Prefers morning meetings|Older versions/);
  const projectPanel = find(tree, node => typeof node.type === 'function' && node.props?.selectedProject);
  assert.deepEqual(projectPanel.props.selectedProject, lane.assistant.projects[0].project);
  assert.ok(projectPanel.props.embedded);
});

test('embedded personal Add note and Edit use the real owner callbacks', async () => {
  const { lane, calls } = fakeLane();
  const h = mount({ lane, embedded: true, initial: 'memory' });
  let tree = h.render();
  assert.equal(find(tree, node => node.props?.['aria-label'] === 'Something to remember'), null);
  button(tree, '＋ Add note').props.onClick(); tree = h.render();
  find(tree, node => node.props?.['aria-label'] === 'Something to remember').props.onChange({ target: { value: 'New personal preference' } }); tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await settle(); tree = h.render();
  assert.deepEqual(calls, [['remember', 'New personal preference']]);
  button(tree, 'Edit').props.onClick(); tree = h.render();
  find(tree, node => node.props?.['aria-label'] === 'Corrected fact').props.onChange({ target: { value: 'Prefers late meetings' } }); tree = h.render();
  button(tree, 'Save').props.onClick(); await settle();
  assert.deepEqual(calls[1], ['correctFact', 'f1', 'Prefers late meetings']);
});

test('embedded activity is chronological and exposes receipt history without fabricated events', () => {
  const { lane } = fakeLane();
  const h = mount({ lane, embedded: true });
  let tree = h.render();
  const rows = findAll(tree, node => node.props?.className === 'personal-panels-row assistant-activity-item');
  assert.equal(rows.length, 2);
  assert.match(textOf(rows[0]), /Draft the vendor reply/);
  assert.ok(find(rows[0], node => node.type === 'time' && node.props.dateTime));
  find(rows[0], node => node.type === 'button' && node.props['aria-expanded'] === false).props.onClick(); tree = h.render();
  assert.match(textOf(tree), /Run history · 1.*verified · o1/s);
  lane.assistant.tasks = []; tree = h.render();
  assert.match(textOf(tree), /No activity yet/);
});

test('opening an assigned project notebook selects it immediately and never shows personal notes', () => {
  const { lane } = fakeLane();
  const project = { hostId: 'alpha', workspaceId: 'repo', cwd: '/repo/apex-deck' };
  lane.assistant.projects = [{ project, tools: 'off' }];
  const h = mount({ lane, embedded: true, initial: 'memory', initialProject: project });
  let tree = h.render();
  assert.doesNotMatch(textOf(tree), /Prefers morning meetings/);
  const panel = find(tree, node => typeof node.type === 'function' && node.props?.selectedProject);
  assert.deepEqual(panel.props.initialProject, project);
  assert.deepEqual(panel.props.selectedProject, project);
  const select = panel.props.notebookControl;
  assert.equal(select.props.value, JSON.stringify(['alpha', 'repo', '/repo/apex-deck']));
  select.props.onChange({ target: { value: 'personal' } }); tree = h.render();
  assert.match(textOf(tree), /Prefers morning meetings/);
  assert.equal(findAll(tree, node => typeof node.type === 'function').length, 0);
});

test('embedded Activity combines real delegated task status and host history with private work', () => {
  const { lane } = fakeLane();
  const project = { hostId: record.hostId, workspaceId: 'repo', cwd: '/repo/apex-deck' };
  const task = { id: 'delegated', brief: 'Review the release', updatedAtMs: now + 1000, revision: 3, status: 'ready_for_review', workers: ['sol'], lineage: { assistant: { hostId: record.hostId, assistantId: record.id }, project }, result: 'Review completed.', resultData: { taskHistory: [{ atMs: now + 100, kind: 'started', text: 'Worker started attempt 1' }, { atMs: now + 1000, kind: 'review', text: 'Worker returned its result for review' }] } };
  const h = mount({ lane, embedded: true, delegatedTasks: [task, { ...task, id: 'other', brief: 'Another assistant secret', lineage: { ...task.lineage, assistant: { hostId: record.hostId, assistantId: 'another' } } }] });
  const tree = h.render();
  assert.match(textOf(tree), /3 tasks/);
  assert.doesNotMatch(textOf(tree), /Another assistant secret/);
  const rows = findAll(tree, node => node.props?.className === 'personal-panels-row assistant-activity-item');
  assert.equal(rows[0].props['data-activity-source'], 'project');
  assert.match(textOf(rows[0]), /Review the releaseReady for review.*Assistant → sol.*apex-deck.*Task history · 2.*revision 3.*Worker returned its result for review.*Worker started attempt 1.*Review completed/s);
  assert.equal(button(rows[0], 'Stop task'), null, 'project task controls must not use the private-task cancellation API');
});

test('native request history without atMs cannot crash the Activity renderer', () => {
  // The captured native assistant_tasks_list response includes an original
  // request entry with kind/text only, followed by timestamped worker events.
  const { lane } = fakeLane();
  const project = { hostId: record.hostId, workspaceId: 'native-project', cwd: '/native/project' };
  const delegated = { id: 'native-completed-task', brief: 'Read-only native QA', status: 'done', workers: ['deepgeek'], revision: 4, updatedAtMs: now, lineage: { assistant: { hostId: record.hostId, assistantId: record.id }, project }, resultData: { taskHistory: [{ kind: 'request', text: 'Original native request' }, { kind: 'completed', text: 'Worker completed read-only task', atMs: now }] } };
  const h = mount({ lane, embedded: true, delegatedTasks: [delegated] });
  const tree = h.render();
  const row = find(tree, node => node.props?.['data-activity-source'] === 'project');
  assert.match(textOf(row), /Original native request/);
  assert.match(textOf(row), /Worker completed read-only task/);
  assert.equal(findAll(row, node => node.type === 'time').length, 2, 'only the task update and dated worker event receive timestamps');
  assert.doesNotMatch(textOf(row), /Invalid Date/);
});


test('Connections browser action opens the shared Chat browser without mounting a second browser', () => {
  const { lane } = fakeLane({ browserView: async () => ({}) });
  let opens = 0;
  const h = mount({ lane, initial: 'connections', onOpenBrowser() { opens++; } });
  button(h.render(), 'Open browser / Take over').props.onClick();
  assert.equal(opens, 1);
});

test('Connections folder Browse fills the local folder input from the native picker', async () => {
  const { lane } = fakeLane({ linkThisMac: async () => {} });
  const h = mount({ lane, initial: 'connections', pickLocalFolder: async () => '/Users/tyler/Projects' });
  let tree = h.render();
  const browse = button(tree, 'Browse…');
  assert.ok(browse);
  browse.props.onClick();
  await Promise.resolve();
  tree = h.render();
  const folderInput = find(tree, node => node.type === 'input' && /Folder on /.test(node.props?.['aria-label'] ?? ''));
  assert.equal(folderInput.props.value, '/Users/tyler/Projects');
});

test('Connections shows the live Sendblue stream, a line alert and the last delivery', async (t) => {
  const status = {
    configured: true, enabled: true, connected: true, sendblueNumber: '+15551234567', ownerNumber: '+15559876543', notices: 'off',
    hostId: 'vps-1', pollingHere: true, undelivered: 0, streamConnected: true, lineStatus: 'BLOCKED',
    lineWarning: 'Another copy is listening.',
    lineHealthNote: 'Sendblue reports +15551234567 is blocked, so texts may not get through.', lastDeliveryStatus: 'DELIVERED',
  };
  const { lane } = fakeLane({ localHostId: 'vps-1', sendblue: async () => status });
  // The panel refreshes the status on a timer; this test reads it by hand.
  const hadWindow = 'window' in globalThis;
  globalThis.window ??= { setInterval: () => 0, clearInterval() {} };
  t.after(() => { if (!hadWindow) delete globalThis.window; });
  const h = mount({ lane, initial: 'connections' });
  h.render();
  await settle();
  let tree = h.render();
  const text = textOf(tree);
  assert.match(text, /Live stream connected on /);
  assert.match(text, /Last reply: Delivered\./);
  const alerts = findAll(tree, node => node.props?.role === 'alert').map(textOf);
  assert.ok(alerts.some(alert => alert.includes('is blocked')), alerts.join(' | '));
  assert.ok(alerts.includes(status.lineWarning));
  assert.doesNotMatch(text, /Older copies/);
  // The stream drops: the panel says it is polling instead, and a healthy line says nothing.
  status.streamConnected = false;
  status.lineStatus = 'ONLINE';
  status.lineHealthNote = null;
  status.lineWarning = null;
  const fallback = mount({ lane, initial: 'connections' });
  fallback.render();
  await settle();
  tree = fallback.render();
  assert.match(textOf(tree), /Polling fallback on /);
  assert.match(textOf(tree), /Older copies.*reply.*warning/);
  assert.ok(!findAll(tree, node => node.props?.role === 'alert').some(node => textOf(node).includes('blocked')));
});

test('document history keeps receipt identity and sends retrieved text only to the isolated viewer', () => {
  const { lane } = fakeLane();
  const task = {
    ...lane.assistant.tasks[1], status: 'done', goal: 'Read public document',
    operation: { tool: 'document.read', host: 'vps-1', argv: ['https://docs.example.invalid/guide'] },
    receipts: [{ opId: 'document-receipt', phase: 'verified', outputExcerpt: 'Remote page text', startedAt: now - 1, finishedAt: now }],
  };
  lane.assistant.tasks = [task];
  const h = mount({ lane, embedded: true });
  const row = find(h.render(), node => node.props?.className === 'personal-panels-row assistant-activity-item');
  find(row, node => node.type === 'button' && node.props['aria-expanded'] === false).props.onClick();
  const tree = h.render();
  assert.match(textOf(tree), /verified · document-receipt/);
  assert.ok(!textOf(tree).includes('Remote page text'));
  assert.equal(find(tree, node => node.type === 'document-reader').props.task, task);
});

test('remote desktop personal notes remain searchable with visible disabled edit and schedule controls', () => {
  const { lane } = fakeLane({ actionLimits: desktopActionLimits('remote', true), remember: undefined, correctFact: undefined, forgetFact: undefined, cancelSchedule: undefined });
  const h = mount({ lane, initial: 'memory', embedded: true });
  const tree = h.render();
  assert.ok(textOf(tree).includes(lane.actionLimits.memory));
  for (const label of ['＋ Add note', 'Edit', 'Forget']) assert.equal(button(tree, label).props.disabled, true, label);
  assert.match(textOf(tree), /Prefers morning meetings/);
  find(tree, node => node.props?.['aria-label'] === 'Search notes').props.onChange({ target: { value: 'missing' } });
  assert.match(textOf(h.render()), /No notes match your search/);
  const scheduled = mount({ lane, initial: 'scheduled' }).render();
  assert.ok(textOf(scheduled).includes(lane.actionLimits.schedule));
  assert.equal(button(scheduled, 'Cancel schedule').props.disabled, true);
});

test('legacy computer links display their saved folders and explain why desktop removal is unavailable', () => {
  const { lane } = fakeLane({ localHostId: 'mac', actionLimits: desktopActionLimits('remote', true) });
  lane.assistant.machines = [{ hostId: 'mac', name: 'Here', folder: '/synthetic' }, { hostId: 'other', name: 'Other', folder: '/another' }];
  const tree = mount({ lane, initial: 'connections' }).render();
  for (const text of ['/synthetic', '/another', lane.actionLimits.machine, lane.actionLimits.unlink]) assert.ok(textOf(tree).includes(text));
  assert.equal(button(tree, 'Remove').props.disabled, true);
  assert.equal(find(tree, node => node.type === 'button' && textOf(node).startsWith('Stop using ')).props.disabled, true);
  assert.equal(button(tree, 'Browse…'), null);
});
