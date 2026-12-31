import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { transform } from 'sucrase';
import * as files from '../src/machineFolder.ts';

async function component(name, window) {
  const source = await readFile(new URL('../src/alfred/' + name + '.tsx', import.meta.url), 'utf8');
  const { code } = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic', production: true });
  const nodes = [], slots = [];
  let i, cleanup;
  const hooks = {
    useRef(value) { return slots[i++] ??= { current: value }; },
    useState(value) {
      const slot = slots[i++] ??= { value };
      return [slot.value, next => { slot.value = next; }];
    },
    useEffect(effect) { cleanup?.(); cleanup = effect(); },
    createElement(type, props, ...children) {
      if (typeof type === 'function') return type(props);
      nodes.push({ ...props, type, text: children.filter(x => typeof x === 'string').join('') });
    },
  };
  const exports = {};
  const load = key => ({ react: hooks, '../machineFolder.ts': files, '../hostFacts.ts': { LOCAL_HOST_REFERENCE: 'this Mac' } })[key];
  new Function('require', 'exports', 'React', 'window', 'setInterval', code)(load, exports, hooks, window, () => null);
  return props => {
    i = nodes.length = 0;
    exports[name](props);
    return text => nodes.find(node => node.text === text || node.type === text);
  };
}
const tick = () => new Promise(resolve => setImmediate(resolve));

test('desktop folder selection requires full pairing and local stop remains available when disconnected', async () => {
  const calls = [];
  const target = files.machineTarget({ id: 'desktop', transport: 'paired', remote: true, tier: 'full', daemonHostId: 'server' },
    'mac', { id: 'a', hostId: 'server', privacy: { localOnly: false } }, true);
  const render = await component('MachineFolder', { apexDeck: { machine: {
    status: async () => ({ state: calls.length ? 'stopped' : 'running', folder: '/approved' }),
    stop: async ref => { calls.push(ref); return { state: 'stopped' }; },
  } } });
  const view = () => render({ target, name: 'Alfred', offline: true });
  view();
  await tick();
  assert.ok(view()('/approved'));
  assert.equal(view()('Stop').disabled, false);
  view()('Stop').onClick();
  await tick();
  assert.deepEqual(calls, [target.ref]);
  assert.equal(view()('Start').disabled, true);
  assert.equal(view()('Remove access').disabled, false);
});

test('shared chat previews a bounded copy, rejects stale confirmation and sends only the confirmed original read', async () => {
  const calls = [];
  const render = await component('MachineWaiting');
  const task = { id: 'step', createdAt: 100, status: 'waiting', parent: 'goal', goal: 'Read invoice',
    operation: { tool: 'machine.read', host: 'mac' }, wait: { kind: 'machine', hostId: 'mac' } };
  const assistant = { id: 'a', hostId: 'server', revision: 4, tasks: [task], privacy: { localOnly: false },
    machines: [{ hostId: 'mac', name: 'Mac', service: { availability: 'asleep' } }] };
  const lane = { assistant, hostName: 'Home', name: 'Alfred', offline: false };
  const view = (visibleFrom = 0) => render({ lane, visibleFrom, hasCancel: () => false });
  assert.equal(view(100)('article'), undefined);
  assert.ok(view()('Waiting for your Mac'));
  assert.equal(view()('article').text, ' · Asleep');
  assert.equal(view()('Cancel step').disabled, true);
  assert.equal(view()('Attach a copy'), undefined);
  lane.taskControls = true;
  assert.equal(view()('Cancel step').disabled, false);
  assert.equal(view()('Attach a copy'), undefined);
  lane.taskControls = false;
  lane.copyMachineFile = async (...args) => calls.push(args);
  assert.equal(view()('Cancel step').disabled, true);
  assert.equal(view()('Attach a copy').disabled, false);
  const pick = async () => {
    view()('Attach a copy').onClick();
    view()('input').onChange({ currentTarget: { files: [new File(['Invoice 503'], 'invoice.txt')] } });
    await tick();
  };
  await pick();
  assert.deepEqual(calls, []);
  assert.equal(view()('pre').text, 'Invoice 503');
  assistant.revision++;
  assert.equal(view()('Use this copy').disabled, true);
  view()('Discard').onClick();
  await pick();
  lane.offline = true;
  assert.equal(view()('Use this copy').disabled, true);
  lane.offline = false;
  view()('Use this copy').onClick();
  await tick();
  assert.deepEqual(calls, [['step', 5, 'Invoice 503']]);
  task.status = 'done';
  assert.equal(view()('article'), undefined);
});

test('preview rejects oversized, invalid and hidden text and machine presence expires', async () => {
  for (const [data, name] of [['é'.repeat(2001), 'x.txt'], ['x', '.secret.md'], [new Uint8Array([0xff]), 'x.csv'], ['x\u0000', 'x.tsv'], ['x', 'x.pdf']]) {
    await assert.rejects(files.previewCopy(new File([data], name)));
  }
  const recent = { lastSeen: 100, service: { availability: 'ready' } };
  assert.equal(files.machinePresence(recent, 101), 'Running');
  assert.equal(files.machinePresence(recent, 80_000), 'Disconnected');
});

test('a running TextEdit step requires task controls, with no file alternative on either client', async () => {
  const render = await component('MachineWaiting', {});
  const task = { id:'text', status:'running', operation:{ tool:'machine.selection', host:'mac' }, parent:'goal', createdAt:2 };
  const assistant = { id:'a', tasks:[task], machines:[{ hostId:'mac',name:'Mac',service:{availability:'ready'} }] };
  let cancelled;
  const lane = { assistant, cancel:async id => { cancelled=id; }, copyMachineFile:async () => assert.fail('must not substitute a file') };
  const view=()=>render({ lane,visibleFrom:0, hasCancel: () => false });
  assert.equal(view()('Attach a copy'),undefined);
  assert.equal(view()('input'),undefined);
  assert.ok(view()('Select text in TextEdit on your Mac and review it there. Only Send once shares the text.'));
  assert.equal(view()('Cancel step').disabled, true);
  lane.taskControls = true;
  view()('Cancel step').onClick();
  assert.equal(cancelled,'text');
  task.status='cancelled';
  assert.equal(view()('article'),undefined);
});

test('an owner can cancel a single waiting goal once even when its progress is outside retained chat', async () => {
  const render = await component('MachineWaiting');
  const task = { id: 'file', parent: 'goal', createdAt: 1, status: 'waiting', operation: { tool: 'machine.read', host: 'mac' },
    wait: { kind: 'machine', hostId: 'mac' } };
  const parent = { id: 'goal', kind: 'goal', wait: { kind: 'children', taskIds: ['file'] } };
  const assistant = { id: 'a', tasks: [task, parent], machines: [{ hostId: 'mac', name: 'Mac', service: {} }] };
  const calls = [];
  const lane = { assistant, taskControls: true, cancel: async id => calls.push(id) };
  const view = visible => render({ lane, visibleFrom: 0, hasCancel: id => visible && id === 'goal' });
  assert.equal(view(true)('button'), undefined);
  parent.wait.taskIds.push('quote');
  assert.equal(view(true)('Cancel step').disabled, false);
  parent.wait.taskIds.pop();
  view(false)('Cancel task').onClick();
  assert.deepEqual(calls, ['goal']);
});

test('a mixed read names the file and the required machine action without confusing service state with task status', async () => {
  const render = await component('MachineWaiting');
  const task = { id: 'file', parent: 'both', createdAt: 1, status: 'waiting', goal: 'Compare my invoice and quote',
    operation: { tool: 'machine.read', host: 'mac', argv: ['invoice3.txt'] }, wait: { kind: 'machine', hostId: 'mac' } };
  const parent = { id: 'both', kind: 'goal', wait: { kind: 'children', taskIds: ['file', 'quote'] } };
  const machine = { hostId: 'mac', name: 'Mac', service: { availability: 'stopped' } };
  const assistant = { id: 'a', tasks: [task, parent], machines: [machine], privacy: {} };
  const calls = [];
  const lane = { assistant, taskControls: true, hostName: 'Server', cancel: async id => calls.push(id), copyMachineFile: async () => {} };
  const view = (visible = true) => render({ lane, visibleFrom: 0, hasCancel: id => id === parent.id, hasSummary: id => visible && id === task.id });
  assert.ok(view(false)(task.goal));
  assert.equal(view()(task.goal), undefined);
  assert.ok(view()('Waiting for your Mac'));
  assert.doesNotMatch(view()('article').text, /Stopped/);
  assert.equal(view()('p').text, 'Open Apex Deck on your Mac to read invoice3.txt. If sharing is paused, choose Start under “Search and read”.');
  assert.ok(view()('Attach a copy'));
  machine.service.availability = 'locked';
  assert.match(view()('p').text, /Unlock your Mac.*invoice3.txt/);
  machine.service.availability = 'asleep';
  assert.match(view()('p').text, /Wake your Mac.*invoice3.txt/);
  machine.service.availability = 'ready';
  machine.lastSeen = Date.now() - 120000;
  assert.match(view()('p').text, /Open Apex Deck on your Mac to read invoice3.txt/);
  machine.lastSeen = Date.now();
  assert.doesNotMatch(view()('p').text, /Open|Stopped|Running/);
  task.operation = { ...task.operation, tool: 'machine.search', argv: ['shipping cost'] };
  assert.match(view()('p').text, /shipping cost/);
  lane.offline = true;
  assert.match(view()('p').text, /Reconnect/);
  assert.ok(view()('Cancel step').disabled);
  lane.offline = false;
  view()('Cancel step').onClick();
  assert.deepEqual(calls, ['file']);
});
