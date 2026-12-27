import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { Capacitor } from '@capacitor/core';
import { phoneShell } from '../src/phoneShell.ts';

// The phone no longer stops at a native prompt before a command: it sends it, and the machine says
// whether this device may do that (apex-daemon authority::access_effect). These tests sit at the real
// wire boundary — the real phone backend, the real command backend, the real daemon client — and count
// both what reached the wire and what reached native code, so "no prompt" is measured, not asserted
// from memory. Keep the real Capacitor proxy and one plugin header, as a paired phone has: the point is
// that nothing is asked of it.
Capacitor.PluginHeaders = [{ name: 'ApexSsh', methods: [{ name: 'authenticateBiometric', rtype: 'promise' }] }];
const { openPhoneHost } = await import('../src/phoneBackend.ts');
const tick = () => new Promise(resolve => setImmediate(resolve));
const machine = { id: 'bio-host', name: 'Test machine', kind: 'server', url: 'wss://example.test', token: 'token' };
const pairedMachine = { id: machine.id, name: machine.name, kind: machine.kind, transport: 'iroh', hostEndpointId: 'ab'.repeat(32), addrs: [], pairedAt: 1 };
const pairedCapabilities = ['alfred_machine_v2', 'alfred_remote_projects_v1', 'alfred_owner_transfer_v1', 'alfred_return_preview_v1', 'alfred_paired_setup_v1'];

async function connected(t, { tier, capabilities = [] } = {}) {
  const native = [];
  Capacitor.nativePromise = (plugin, method, options) => {
    native.push({ plugin, method, options });
    throw new Error('Nothing on the phone should ask for authentication any more.');
  };
  const sent = [];
  let hear;
  const host = openPhoneHost(tier ? pairedMachine : machine, async () => ({
    send(text) {
      const frame = JSON.parse(text);
      sent.push(frame);
      if (frame.cmd !== 'hello') queueMicrotask(() => hear(JSON.stringify({ id: frame.id, ok: 'done' })));
    },
    onLine(cb) { hear = cb; }, onClose() {}, close() {},
  }), phoneShell({ machineName: machine.name }));
  t.after(() => host.close());
  const starting = host.start();
  await tick();
  hear(JSON.stringify({ id: sent[0].id, ok: {
    host_id: machine.id, boot_id: 'boot', protocol: 1, last_seq: 0, resumed: false,
    access: tier ? { tier } : undefined,
    capabilities: ['monitor_watch_v1', 'assistant_workspace_v4', ...capabilities],
  } }));
  await starting;
  sent.length = 0;
  return { backend: host.backend, sent, native };
}

test('checked work in a conversation never falls back to older task controls on reconnect', async t => {
  const features = ['assistant_conversation_handoff_v1', 'assistant_task_lifecycle_v1'];
  const args = {assistantId:'a',expectedHostId:machine.id,expectedRevision:3};
  const calls = [
    ['personal_handoff_control',{...args,action:'stop',taskId:'t',requestId:'r',expectedTaskRevision:5}],
    ['personal_task_lifecycle',{...args,action:'delete',task:{source:'delegated',taskId:'t',revision:5}}],
  ];
  const old = await connected(t, {tier:'full',capabilities:features});
  for (const [cmd, input] of calls) await assert.rejects(old.backend.call(cmd,input),/updated machine/);
  assert.deepEqual(old.sent,[]);
  const current = await connected(t, {tier:'full',capabilities:[...features,'alfred_worker_threads_v1']});
  for (const [cmd,input] of calls) assert.equal(await current.backend.call(cmd,input),'done');
  assert.deepEqual(current.sent.map(({cmd,args})=>[cmd,args]),calls);
});

// Every command the daemon treats as able to carry access, read from the daemon itself. Typed routes
// are exercised where the phone has one, because the guard and the typed method both end at the wire.
const raising = [
  ['room_add_participant', b => b.roomAddParticipant('room', { id: 'bot', access: 'full' })],
  ['room_update_participant', b => b.roomUpdateParticipant('room', { id: 'bot', access: 'full' })],
  ['room_create', b => b.roomCreate('room', [], {}, '/project')],
  ['room_import', b => b.roomImport('room', {}, '/project')],
  ['room_fork', b => b.roomFork('room', 'fork', 1)],
  ['session_save', b => b.sessionSave({ profiles: [{ access: 'full' }] })],
  ['settings_save', b => b.settingsSave({ access: 'full' })],
  ['room_delete', b => b.roomDelete('room')],
];

for (const [command, typed] of raising) {
  const routes = [['raw', b => b.call(command, { marker: command })], ['typed', typed]];
  for (const [route, invoke] of routes) {
    test(`${route} ${command} goes straight to the wire with no prompt`, async t => {
      const { backend, sent, native } = await connected(t);
      assert.equal(await invoke(backend), 'done');
      assert.deepEqual(native, [], 'nothing may ask the phone for authentication');
      assert.equal(sent.length, 1);
      assert.equal(sent[0].cmd, command);
    });
  }
}

test('deleting a thread needs no prompt: the confirm the user sees is the confirmation', async t => {
  const { backend, sent, native } = await connected(t);
  assert.equal(await backend.call('room_delete', { id: 'room' }), 'done');
  assert.deepEqual(native, []);
  assert.equal(sent[0].cmd, 'room_delete');
  assert.deepEqual(sent[0].args, { id: 'room' });
});

test('the args a caller passed are the args on the wire, unchanged', async t => {
  const { backend, sent } = await connected(t);
  const args = { folder: '/project', nested: { access: 'full' }, list: [1, 2, 3] };
  await backend.call('folder_accept', args);
  assert.deepEqual(sent[0].args, { folder: '/project', nested: { access: 'full' }, list: [1, 2, 3] });
});

test('two commands in flight both reach the wire, in the order they were called', async t => {
  const { backend, sent, native } = await connected(t);
  await Promise.all([
    backend.call('folder_accept', { folder: '/first' }),
    backend.call('folder_accept', { folder: '/second' }),
  ]);
  assert.deepEqual(sent.map(frame => frame.args), [{ folder: '/first' }, { folder: '/second' }]);
  assert.deepEqual(native, []);
});

test('a command name that is not a string is refused before it reaches the wire', async t => {
  const { backend, sent, native } = await connected(t);
  for (const cmd of [new String('folder_accept'), { toJSON: () => 'settings_save' }, 42, null, undefined]) {
    await assert.rejects(backend.call(cmd, {}), /Invalid phone command/);
  }
  assert.deepEqual(sent, []);
  assert.deepEqual(native, []);
});

test('every daemon access_effect Raises arm reaches the real phone wire intact', async t => {
  // The cross-language drift check that outlived the local prompt: the phone must not rename, drop or
  // mangle a command the machine classifies as able to carry access. Whether it is allowed is the
  // machine's answer, so the command has to arrive for that answer to exist.
  const source = readFileSync(new URL('../crates/apex-daemon/src/authority.rs', import.meta.url), 'utf8');
  const body = source.split('pub fn access_effect(')[1].split('match command {')[1].split('\n}\n')[0]
    .replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/[^\n]*/g, '');
  // Keep multiline Rust guards out of the command capture and stop at the first arm arrow.
  const arms = [...body.matchAll(/((?:\w+\s*\{[^}]*\}\s*\|?\s*)+)(?:if\b(?:(?!=>)[^{}])*)?=>\s*Raises\b/g)];
  assert.equal(arms.length, [...body.matchAll(/=>\s*Raises\b/g)].length, 'every Raises arm must be understood by drift coverage');
  const commands = arms.flatMap(arm => [...arm[1].matchAll(/(\w+)\s*\{/g)])
    .map(match => match[1].replace(/[A-Z]/g, (letter, at) => (at ? '_' : '') + letter.toLowerCase()));
  assert.ok(commands.includes('folder_accept') && commands.includes('monitor_watch_save'), 'must discover daemon raising arms');
  for (const command of ['personal_workspace_configure', 'personal_configure', 'personal_machine_copy', 'personal_project_request', 'personal_transfer']) {
    assert.ok(commands.includes(command), 'must discover raising arm for ' + command);
  }
  const { backend, sent, native } = await connected(t, { tier: 'full', capabilities: pairedCapabilities });
  for (const command of commands) assert.equal(await backend.call(command, { marker: command }), 'done', `${command} must reach the machine`);
  assert.deepEqual(sent.map(frame => frame.cmd), commands);
  assert.deepEqual(sent.map(frame => frame.args), commands.map(marker => ({ marker })));
  assert.deepEqual(native, [], 'no raise may stop at a local prompt');
});

test('a peer without return verification cannot receive transfer commands from the phone transport', async t => {
  const capabilities = pairedCapabilities.filter(cap => cap !== 'alfred_return_preview_v1');
  const { backend, sent, native } = await connected(t, { tier: 'full', capabilities });
  await assert.rejects(backend.call('personal_transfer', { request: { step: 'inspect' } }), /verify the return copy/);
  assert.deepEqual(sent, []);
  assert.deepEqual(native, []);
});

test('file copy and remote project requests stop before the phone wire without both full access and host support', async t => {
  for (const tier of [undefined, 'read_only', 'chat', 'full']) {
    const { backend, sent, native } = await connected(t, { tier, capabilities: tier === 'full' ? [] : pairedCapabilities });
    await assert.rejects(backend.call('personal_machine_copy', {}), /full access.*copy/);
    await assert.rejects(backend.call('personal_project_request', {}), /full access.*project work/);
    assert.deepEqual(sent, []);
    assert.deepEqual(native, []);
  }
});
