import test from 'node:test';
import assert from 'node:assert/strict';
import { SHARED, SHARED_STORE, SharedSettings } from '../src/sharedSettings.ts';

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
const storage = (kept = {}) => ({ kept, getItem: (key) => kept[key] ?? null, setItem: (key, value) => { kept[key] = value; } });

/** A machine that keeps its own settings, as the host does. */
function machine(id, settings = {}, options = {}) {
  const raw = { telemetryLayerMode: 'off', autoCompact: false, ...settings };
  const heard = new Set();
  const calls = [];
  const backend = {
    supports: (name) => !options.without?.includes(name),
    onSettingsChanged: async (cb) => { heard.add(cb); return () => heard.delete(cb); },
    call: async (command, args) => {
      if (command === 'settings_load') return structuredClone(raw);
      calls.push([command, args]);
      if (options.refuse) throw new Error(options.refuse);
      if (command === 'settings_telemetry_layer_set') { raw.telemetryLayerMode = args.mode; return { mode: args.mode }; }
      if (command === 'settings_auto_compact_set') { raw.autoCompact = args.enabled; return { enabled: args.enabled }; }
      if (command === 'settings_agents_open_pull_requests_set') { raw.agentsOpenPullRequests = args.enabled; return { enabled: args.enabled }; }
      if (command === 'settings_agent_copies_set') { raw.agentCopies = args; return args; }
      throw new Error(command);
    },
  };
  return { id, name: id.toUpperCase(), online: true, backend, raw, calls, heard, there: (next) => { Object.assign(raw, next); for (const cb of heard) cb(structuredClone(raw)); } };
}
const start = async (list, store = storage()) => { const shared = new SharedSettings(store); shared.setMachines(list); await settle(); return shared; };

test('one change reaches every machine that has the setting', async () => {
  const mac = machine('mac'), vps = machine('vps'), old = machine('old', {}, { without: ['telemetry_layer_v1'] });
  const shared = await start([mac, vps, old]);
  assert.deepEqual(shared.view('emoji'), { value: 'off', busy: false, tags: [] });
  await shared.save('emoji', 'full');
  assert.equal(mac.raw.telemetryLayerMode, 'full'); assert.equal(vps.raw.telemetryLayerMode, 'full');
  assert.deepEqual(old.calls, [], 'an older machine is left alone, and has no tag');
  assert.deepEqual(shared.view('emoji'), { value: 'full', busy: false, tags: [] });
});

test('a machine that differs says so, and can match or stay apart', async () => {
  const mac = machine('mac'), vps = machine('vps', { autoCompact: true });
  const shared = await start([mac, vps]);
  assert.deepEqual(shared.view('compact').tags, [{ kind: 'differs', id: 'vps', name: 'VPS', words: 'On', kept: false, away: false }]);
  shared.keep('compact', 'vps');
  await shared.save('compact', true); await shared.save('compact', false);
  assert.equal(vps.raw.autoCompact, true, 'set apart, so later changes pass it by');
  assert.equal(shared.view('compact').tags[0].kept, true);
  await shared.match('compact', 'vps');
  assert.equal(vps.raw.autoCompact, false);
  await shared.save('compact', true);
  assert.equal(vps.raw.autoCompact, true, 'and it follows again');
});

test('a machine that is away gets the change when it is back, also after a restart', async () => {
  const mac = machine('mac'), vps = machine('vps'), store = storage();
  let shared = await start([mac, vps], store);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'minimal');
  assert.deepEqual(vps.calls, []);
  assert.deepEqual(shared.view('emoji').tags, [{ kind: 'waiting', id: 'vps', name: 'VPS' }]);
  shared.close();
  shared = new SharedSettings(store);
  shared.setMachines([]); shared.setMachines([mac, { ...vps, online: false }]);
  assert.equal(shared.view('emoji').tags[0].kind, 'waiting');
  shared.setMachines([mac, vps]); await settle();
  assert.equal(vps.raw.telemetryLayerMode, 'minimal');
  assert.deepEqual(shared.view('emoji').tags, []);
});

test('a change made there while it was away wins over the one that waited', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'minimal');
  vps.raw.telemetryLayerMode = 'full';
  shared.setMachines([mac, vps]); await settle();
  assert.equal(vps.raw.telemetryLayerMode, 'full'); assert.deepEqual(vps.calls, []);
  assert.deepEqual(shared.view('emoji').tags, [{ kind: 'differs', id: 'vps', name: 'VPS', words: 'Full', kept: false, away: false }]);
});

test('changing it back before the machine returns sends nothing', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'minimal'); await shared.save('emoji', 'off');
  assert.deepEqual(shared.view('emoji').tags, []);
  shared.setMachines([mac, vps]); await settle();
  assert.deepEqual(vps.calls, []);
});

test('a refusal is shown on its machine, and a protected server points to the phone', async () => {
  const mac = machine('mac'), vps = machine('vps', {}, { refuse: 'Raising access is only allowed from a paired device on this Linux host' });
  const shared = await start([mac, vps]);
  await shared.save('copies', { enabled: false, maxPerAgent: 4 });
  const [tag] = shared.view('copies').tags;
  assert.equal(tag.kind, 'failed'); assert.equal(tag.phoneOnly, true); assert.equal(tag.name, 'VPS');
  assert.equal(shared.view('copies').value.enabled, false);
});

test('when the first machine refuses, the control shows what the others took, and a retry sends that', async () => {
  const mac = machine('mac', { agentCopies: { enabled: true, maxPerAgent: 4 } }, { refuse: 'Raising access is only allowed from a paired device on this Linux host' });
  const vps = machine('vps', { agentCopies: { enabled: true, maxPerAgent: 4 } });
  const shared = await start([mac, vps]);
  await shared.save('copies', { enabled: false });
  const view = shared.view('copies');
  assert.equal(view.value.enabled, false);
  assert.deepEqual(view.tags.map((tag) => [tag.kind, tag.id]), [['failed', 'mac']], 'the other machine did nothing wrong');
  mac.calls.length = 0;
  await shared.match('copies', 'mac');
  assert.deepEqual(mac.calls, [['settings_agent_copies_set', { enabled: false, maxPerAgent: 4 }]]);
  await shared.save('copies', { enabled: true });
  assert.deepEqual(shared.view('copies').tags, [], 'going back clears it: the first machine never changed');
});

test('when every machine refuses, the control stays on what they have, and a retry still sends the change', async () => {
  const mac = machine('mac', {}, { refuse: 'disk full' });
  const shared = await start([mac]);
  await shared.save('compact', true);
  assert.equal(shared.view('compact').value, false);
  mac.calls.length = 0;
  await shared.match('compact', 'mac');
  assert.deepEqual(mac.calls, [['settings_auto_compact_set', { enabled: true }]]);
});

test('changing how many copies never turns copies on, and the switch keeps each count', async () => {
  const mac = machine('mac', { agentCopies: { enabled: true, maxPerAgent: 4 } }), vps = machine('vps', { agentCopies: { enabled: false, maxPerAgent: 2 } });
  const shared = await start([mac, vps]);
  await shared.save('copies', { maxPerAgent: 5 });
  assert.deepEqual([mac.raw.agentCopies, vps.raw.agentCopies], [{ enabled: true, maxPerAgent: 5 }, { enabled: false, maxPerAgent: 5 }]);
  vps.there({ agentCopies: { enabled: false, maxPerAgent: 2 } });
  await shared.save('copies', { enabled: false });
  assert.deepEqual([mac.raw.agentCopies, vps.raw.agentCopies], [{ enabled: false, maxPerAgent: 5 }, { enabled: false, maxPerAgent: 2 }]);
});

test('more room for agents is never given to a machine that is away', async () => {
  const mac = machine('mac', { agentsOpenPullRequests: false }), vps = machine('vps', { agentsOpenPullRequests: false });
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('pullRequests', true);
  assert.equal(mac.raw.agentsOpenPullRequests, true);
  assert.deepEqual(shared.view('pullRequests').tags, [{ kind: 'differs', id: 'vps', name: 'VPS', words: 'Off', kept: false, away: true }]);
  shared.setMachines([mac, vps]); await settle();
  assert.deepEqual(vps.calls, [], 'it waits for a person');
  await shared.match('pullRequests', 'vps');
  assert.equal(vps.raw.agentsOpenPullRequests, true);
  // Less room does wait and arrive.
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('pullRequests', false);
  assert.equal(shared.view('pullRequests').tags[0].kind, 'waiting');
  shared.setMachines([mac, vps]); await settle();
  assert.equal(vps.raw.agentsOpenPullRequests, false);
});

test('a newer choice on another device calls off a change that still waits', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'full');
  mac.there({ telemetryLayerMode: 'off' });
  assert.deepEqual(shared.view('emoji').tags, []);
  shared.setMachines([mac, vps]); await settle();
  assert.deepEqual(vps.calls, []);
});

test('turning copies off still reaches a machine that is away when the counts differ', async () => {
  const mac = machine('mac', { agentCopies: { enabled: true, maxPerAgent: 3 } }), vps = machine('vps', { agentCopies: { enabled: true, maxPerAgent: 5 } });
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('copies', { enabled: false });
  mac.there({}); // the host tells every device what it saved
  assert.equal(shared.view('copies').tags[0].kind, 'waiting');
  shared.setMachines([mac, vps]); await settle();
  assert.deepEqual(vps.raw.agentCopies, { enabled: false, maxPerAgent: 5 });
  // Turned back on elsewhere, it no longer waits.
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('copies', { maxPerAgent: 2 });
  mac.there({ agentCopies: { enabled: false, maxPerAgent: 4 } });
  assert.notEqual(shared.view('copies').tags[0].kind, 'waiting');
});

test('a machine that goes away again mid-way keeps the rest waiting', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  const away = { ...vps, online: false, backend: null };
  shared.setMachines([mac, away]);
  await shared.save('emoji', 'full'); await shared.save('compact', true);
  const dropping = { ...vps, backend: { ...vps.backend, call: async (command, args) => {
    if (command === 'settings_load') return vps.backend.call(command, args);
    shared.setMachines([mac, away]); throw new Error('Connection lost');
  } } };
  shared.setMachines([mac, dropping]); await settle();
  assert.equal(shared.view('emoji').tags[0].kind, 'waiting'); assert.equal(shared.view('compact').tags[0].kind, 'waiting');
  shared.setMachines([mac, vps]); await settle();
  assert.equal(vps.raw.telemetryLayerMode, 'full'); assert.equal(vps.raw.autoCompact, true);
});

test('a change can be called off while an earlier one is still on its way', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'full'); await shared.save('compact', true);
  let go; const gate = new Promise((done) => { go = done; });
  shared.setMachines([mac, { ...vps, backend: { ...vps.backend, call: async (command, args) => { if (command === 'settings_telemetry_layer_set') await gate; return vps.backend.call(command, args); } } }]);
  await settle();
  await shared.save('compact', false);
  go(); await settle();
  assert.equal(mac.raw.autoCompact, false); assert.equal(vps.raw.autoCompact, false); assert.equal(vps.raw.telemetryLayerMode, 'full');
});

test('with every machine away, more room for agents says it was not made', async () => {
  const mac = machine('mac', { agentsOpenPullRequests: false });
  const shared = await start([mac]);
  shared.setMachines([{ ...mac, online: false }]);
  await shared.save('pullRequests', true);
  assert.equal(shared.view('pullRequests').value, false); assert.equal(shared.view('pullRequests').tags[0].kind, 'failed');
  shared.setMachines([mac]); await settle();
  assert.deepEqual(mac.calls, []); assert.deepEqual(shared.view('pullRequests').tags, [], 'and stops saying so once it is back');
  await shared.save('pullRequests', true);
  assert.equal(mac.raw.agentsOpenPullRequests, true); assert.deepEqual(shared.view('pullRequests').tags, []);
});

test('a machine that is back is not sent anything built on what it had before it left', async () => {
  const on = { agentCopies: { enabled: true, maxPerAgent: 3 } };
  const mac = machine('mac', on), vps = machine('vps', on);
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  vps.raw.agentCopies = { enabled: false, maxPerAgent: 3 };
  let answer; const slow = { ...vps, backend: { ...vps.backend, call: (command, args) => command === 'settings_load' ? new Promise((done) => { answer = () => done(structuredClone(vps.raw)); }) : vps.backend.call(command, args) } };
  shared.setMachines([mac, slow]); await settle();
  await shared.save('copies', { maxPerAgent: 2 });
  answer(); await settle();
  assert.equal(vps.raw.agentCopies.enabled, false); assert.deepEqual(vps.calls, []);
});

test('a send that dies does not replace the newer change that waits', async () => {
  const mac = machine('mac', { agentCopies: { enabled: true, maxPerAgent: 5 } });
  let fail; const held = { ...mac, backend: { ...mac.backend, call: (command, args) => command === 'settings_load' ? mac.backend.call(command, args) : new Promise((_, no) => { fail = no; }) } };
  const shared = await start([held]);
  const older = shared.save('copies', { maxPerAgent: 3 });
  shared.setMachines([{ ...mac, online: false }]);
  await shared.save('copies', { enabled: false });
  fail(new Error('Connection lost')); await older;
  shared.setMachines([mac]); await settle();
  assert.deepEqual(mac.raw.agentCopies, { enabled: false, maxPerAgent: 5 });
});

test('a choice made just as a machine returns beats the one that waited for it', async () => {
  const mac = machine('mac'), vps = machine('vps');
  let answer; const load = vps.backend.call;
  const shared = await start([mac, vps]);
  shared.setMachines([mac, { ...vps, online: false }]);
  await shared.save('emoji', 'full');
  const slow = { ...vps, backend: { ...vps.backend, call: (command, args) => command === 'settings_load' ? new Promise((done) => { answer = () => done(load(command, args)); }) : load(command, args) } };
  shared.setMachines([mac, slow]); await settle();
  await shared.save('emoji', 'off');
  answer(); await settle();
  assert.equal(vps.raw.telemetryLayerMode, 'off'); assert.deepEqual(vps.calls, []);
});

test('with every machine set apart, a change stays on the first one', async () => {
  const mac = machine('mac'), vps = machine('vps', { autoCompact: true });
  const shared = await start([mac, vps]);
  shared.keep('compact', 'vps'); shared.keep('compact', 'mac');
  await shared.save('compact', true); await shared.save('compact', false);
  assert.equal(mac.raw.autoCompact, false); assert.equal(vps.raw.autoCompact, true); assert.deepEqual(vps.calls, []);
});

test('a machine that drops out mid-change gets it when it is back', async () => {
  const mac = machine('mac'), vps = machine('vps');
  const shared = await start([mac, vps]);
  const dropping = { ...vps, backend: { ...vps.backend, call: async () => { shared.setMachines([mac, { ...vps, online: false }]); throw new Error('Connection lost'); } } };
  shared.setMachines([mac, dropping]);
  await shared.save('emoji', 'full');
  assert.deepEqual(shared.view('emoji').tags, [{ kind: 'waiting', id: 'vps', name: 'VPS' }]);
  shared.setMachines([mac, vps]); await settle();
  assert.equal(vps.raw.telemetryLayerMode, 'full');
});

test('a change made on another device shows here', async () => {
  const mac = machine('mac'); const shared = await start([mac]);
  let told = 0; shared.subscribe(() => told++);
  mac.there({ autoCompact: true });
  assert.equal(shared.view('compact').value, true); assert.ok(told > 0);
  shared.setMachines([{ ...mac, online: false }]);
  assert.equal(mac.heard.size, 0, 'it stops listening to a machine that is away');
});

test('a removed machine is forgotten, and a broken store starts over', async () => {
  const mac = machine('mac'), vps = machine('vps'), store = storage();
  const shared = await start([mac, vps], store);
  shared.setMachines([mac]);
  assert.deepEqual(Object.keys(JSON.parse(store.kept[SHARED_STORE]).seen), ['mac']);
  shared.setMachines([]);
  assert.deepEqual(Object.keys(JSON.parse(store.kept[SHARED_STORE]).seen), [], 'the last one too');
  assert.equal(new SharedSettings(storage({ [SHARED_STORE]: '{' })).view('emoji').value, null);
});

test('every shared setting reads its own default from an empty file', () => {
  assert.deepEqual(Object.fromEntries(Object.entries(SHARED).map(([key, item]) => [key, item.words(item.read({}))])),
    { suggestions: SHARED.suggestions.words(SHARED.suggestions.read({})), emoji: 'Off', compact: 'Off', codeMode: 'On', copies: 'Up to 4', pullRequests: 'Off', skills: 'On' });
});
