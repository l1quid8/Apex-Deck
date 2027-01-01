import test from 'node:test';
import assert from 'node:assert/strict';
import { setImmediate as tick } from 'node:timers/promises';
import { generateKeyPairSync } from 'node:crypto';
import { desktopEndpoint, sshControlLink } from '../desktop/sshControl.mjs';
import { RELAY } from '../shared/relayUrl.mjs';

const device = '1'.repeat(64), endpoint = '2'.repeat(64);
const git = 'room_thread_git_action';
const args = { id: 'thread', action: { kind: 'open_pr', expected: { head: 'test' } } };

function fixture(options = {}) {
  const host = { id: 'saved', ssh: 'me@machine', daemonHostId: 'owner' };
  const writes = [], commands = [], replies = [], ordinary = [];
  let receive, primary = true, prompts = 0, closed = 0;
  const hello = { protocol: 1, host_id: 'owner' };
  const answers = {
    hello, remote_info: { enabled: true, relay: RELAY, endpoint_id: endpoint, advertise: [] },
    devices_list: { devices: [], revoked: [] }, trust_status: { platform: 'linux', trusted: true, epoch: 'v1' },
    pair_start: { invitation: 'one', link: 'invitation' },
    pair_wait: { claim_id: 'claim', code: '123 456', phone_id: device },
    pair_approve: {}, pair_cancel: null, ...options.answers,
  };
  const wire = sshControlLink({
    handlers: { onLine: line => replies.push(JSON.parse(line)), onClose() {} },
    current: () => ({ ...host }), device: () => device,
    focused: options.focused ?? (() => true),
    confirm: async () => { prompts++; return options.confirm?.(host) ?? true; },
    openSsh(cb) {
      if (primary) { primary = false; return { send: line => ordinary.push(JSON.parse(line)), close() {} }; }
      return { close() {}, send(line) {
        const { id, cmd } = JSON.parse(line);
        commands.push(cmd);
        assert.ok(Object.hasOwn(answers, cmd), 'no protected command on SSH');
        cb.onLine(JSON.stringify({ id, ok: answers[cmd] }));
        if (cmd === 'pair_wait' && options.late) setImmediate(() => receive({ type: 'pairCode', code: '123 456' }));
        if (cmd === 'pair_approve') receive({ type: 'pairDone', hostId: 'owner', hostEndpointId: endpoint, tier: 'full', ...options.made });
      } };
    },
    pair(link, callback) {
      assert.equal(link, 'invitation');
      receive = callback;
      if (!options.late) queueMicrotask(() => receive({ type: 'pairCode', code: '123 456' }));
      return { close() {} };
    },
    openPaired(target, cb) {
      assert.equal(target.hostEndpointId, endpoint);
      return { close() { closed++; }, send(line) {
        const { id, cmd, args } = JSON.parse(line);
        if (cmd === 'hello') cb.onLine(JSON.stringify({ id, ok: { ...hello, access: { tier: 'full' }, ...options.welcome } }));
        else {
          writes.push({ cmd, args });
          if (options.disconnect) cb.onClose('lost');
          else cb.onLine(JSON.stringify({ id, ok: 'accepted' }));
        }
      } };
    },
  });
  return { host, commands, replies, writes, ordinary, wire, get prompts() { return prompts; }, get closed() { return closed; },
    async send(cmd = git, id = 42, click = false) {
      wire.send(JSON.stringify({ id, cmd, args }), click);
      await tick(); await tick();
      return replies.find(r => r.id === id);
    } };
}

test('desktop endpoint matches the bridge Ed25519 public key', () => {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const seed = Buffer.from(privateKey.export({ format: 'jwk' }).d, 'base64url');
  assert.equal(desktopEndpoint([...seed]), Buffer.from(publicKey.export({ format: 'jwk' }).x, 'base64url').toString('hex'));
});

for (const late of [false, true]) test('either code order grants once and sends Git only on the verified session ' + late, async () => {
  const f = fixture({ late });
  await f.send('room_state', 1);
  assert.deepEqual(f.ordinary, [{ id: 1, cmd: 'room_state', args }]);
  assert.deepEqual(await f.send(), { id: 42, ok: 'accepted' });
  assert.equal((await f.send('project_triage_merge', 43)).ok, 'accepted');
  assert.deepEqual(f.writes, [{ cmd: git, args }, { cmd: 'project_triage_merge', args }]);
  assert.equal(f.prompts, 1);
  f.wire.close();
  assert.equal(f.closed, 1);
});

test('background reads do not enroll, a later click can, and existing grants need no prompt', async () => {
  const f = fixture();
  assert.match((await f.send('project_triage_queue', 3)).err, /enable Control/);
  assert.match((await f.send('search_open', 4)).err, /Search needs this machine paired/);
  assert.equal(f.prompts, 0);
  assert.equal((await f.send()).ok, 'accepted');
  const existing = fixture({ answers: { devices_list: { devices: [{ endpointId: device }] } } });
  assert.equal((await existing.send()).ok, 'accepted');
  assert.equal(existing.prompts, 0);
  assert.ok(!existing.commands.includes('pair_start'));
});

for (const [label, options] of Object.entries({
  cancellation: { confirm: () => false },
  edited: { confirm: host => { host.ssh = 'replacement'; return true; } },
  changed: { answers: { hello: { protocol: 1, host_id: 'other' } } },
  untrusted: { answers: { trust_status: { platform: 'linux', trusted: false } } },
  revoked: { answers: { devices_list: { devices: [], revoked: [{ endpointId: device }] } } },
  mismatch: { answers: { pair_wait: { claim_id: 'c', phone_id: device, code: '654 321' } } },
  wrongDevice: { answers: { pair_wait: { claim_id: 'c', phone_id: endpoint, code: '123 456' } } },
  revokedDuringSetup: { answers: { pair_wait: { claim_id: 'c', phone_id: device, code: '123 456', previously_revoked_at: 1 } } },
  endpoint: { made: { hostEndpointId: device } },
  grant: { made: { tier: 'chat' } },
  wrongHost: { welcome: { host_id: 'other' } },
  reduced: { welcome: { access: { tier: 'read_only' } } },
})) test('no protected action after ' + label, async () => {
  const f = fixture(options);
  assert.ok((await f.send()).err);
  assert.deepEqual(f.writes, []);
  assert.deepEqual(f.ordinary, []);
  if (!options.made && !options.welcome) assert.ok(!f.commands.includes('pair_approve'));
  if (options.answers?.pair_wait) assert.ok(f.commands.includes('pair_cancel'));
});

test('losing a reply never retries on either transport', async () => {
  const f = fixture({ disconnect: true });
  assert.match((await f.send()).err, /before retrying/);
  assert.equal(f.writes.length, 1);
  assert.deepEqual(f.ordinary, []);
});

test('closing the original connection during consent cannot approve or publish a stale reply', async () => {
  const f = fixture({ confirm: () => { f.wire.close(); return true; } });
  assert.equal(await f.send(), undefined);
  assert.ok(!f.commands.includes('pair_start'));
  assert.deepEqual(f.writes, []);
});

test('search alone cannot enroll and uses the paired session for the entire search lane', async () => {
  const f = fixture();
  assert.match((await f.send('search_open', 1)).err, /needs this machine paired/);
  assert.equal(f.prompts, 0);
  assert.ok(!f.commands.includes('pair_start'));
  await f.send();
  for (const [i, cmd] of ['search_open', 'search', 'search_cancel'].entries()) {
    assert.equal((await f.send(cmd, i + 2)).ok, 'accepted');
  }
  assert.deepEqual(f.writes.map(w => w.cmd), [git, 'search_open', 'search', 'search_cancel']);
});

test('a concurrent action cannot share an enrollment confirmation', async () => {
  const f = fixture({ late: true });
  const first = f.send();
  const second = f.send(git, 43);
  assert.match((await second).err, /in progress/);
  assert.equal((await first).ok, 'accepted');
  assert.equal(f.writes.length, 1);
});

test('terminal controls keep working before enrollment and use the verified session after it', async () => {
  const f = fixture();
  await f.send('room_set_plan', 1);
  assert.equal(f.ordinary[0].cmd, 'room_set_plan');
  assert.equal(f.prompts, 0);
  await f.send();
  const commands = ['room_set_plan', 'room_runner_start', 'room_runner_action', 'room_remove_participant'];
  for (const [i, cmd] of commands.entries()) await f.send(cmd, i + 2);
  assert.deepEqual(f.writes.map(w => w.cmd), [git, ...commands]);
  assert.equal(f.ordinary.length, 1);
});

test('the verified Git click enrolls once without another prompt', async () => {
  const f = fixture({ confirm: () => false });
  await f.send('project_triage_queue', 2);
  assert.equal((await f.send(git, 42, true)).ok, 'accepted');
  assert.equal(f.prompts, 0);
  assert.deepEqual(f.writes, [{ cmd: git, args }]);
  assert.equal(f.commands.filter(cmd => cmd === 'pair_approve').length, 1);
});

test('a Git click cannot enroll for a different command, a revoked Mac or after focus loss', async () => {
  const other = fixture({ confirm: () => false });
  assert.ok((await other.send('room_fork', 1, true)).err);
  assert.equal(other.prompts, 1);
  let focused = true;
  const lost = fixture({ late: true, focused: () => focused });
  const result = lost.send(git, 1, true);
  await tick();
  focused = false;
  assert.ok((await result).err);
  assert.ok(lost.commands.includes('pair_cancel'));
  const revoked = fixture({ answers: { devices_list: { devices: [], revoked: [{ endpointId: device }] } } });
  assert.match((await revoked.send(git, 1, true)).err, /revoked/);
  for (const f of [other, lost, revoked]) {
    assert.ok(!f.commands.includes('pair_approve'));
    assert.deepEqual(f.writes, []);
  }
});

test('two actions waiting on a background read cannot share the first click', async () => {
  const f = fixture({ late: true, confirm: () => false });
  const [read, gitReply, other] = await Promise.all([
    f.send('project_triage_queue', 2), f.send(git, 42, true), f.send('room_fork', 43),
  ]);
  assert.match(read.err, /enable Control/);
  assert.equal(gitReply.ok, 'accepted');
  assert.match(other.err, /in progress/);
  assert.deepEqual(f.writes, [{ cmd: git, args }]);
  assert.equal(f.prompts, 0);
});
