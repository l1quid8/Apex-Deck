import test from 'node:test';
import assert from 'node:assert/strict';
const mod=await import('../desktop/hostIdentity.mjs').catch(()=>({}));
const welcome={protocol:1,host_id:'daemon-a',boot_id:'boot-a',last_seq:0,resumed:false};
test('welcome identity requires protocol and refuses retargets',()=>{
  assert.equal(typeof mod.checkWelcome,'function');
  assert.equal(mod.checkWelcome(undefined,welcome),'daemon-a');
  assert.throws(()=>mod.checkWelcome('daemon-b',welcome),/identity|different/i);
  assert.throws(()=>mod.checkWelcome(undefined,{...welcome,host_id:''}),/identity|id/i);
  assert.throws(()=>mod.checkWelcome(undefined,{...welcome,protocol:2}),/protocol/i);
});
test('identity binding refuses an existing alias and preserves the command',()=>{
  assert.equal(typeof mod.bindHostIdentity,'function');
  const state={hosts:[{id:'at',name:'AT',ssh:'at',command:'/opt/apex-daemon'},{id:'other',name:'Other',daemonHostId:'daemon-b'}]};
  const bound=mod.bindHostIdentity(state,'at',welcome);
  assert.equal(bound.hosts[0].daemonHostId,'daemon-a');assert.equal(bound.hosts[0].command,'/opt/apex-daemon');
  assert.throws(()=>mod.bindHostIdentity(bound,'at',{...welcome,host_id:'daemon-b'}),/identity|different/i);
  assert.throws(()=>mod.bindHostIdentity(state,'at',{...welcome,host_id:'daemon-b'}),/already/i);
});
test('identity binding follows valid relay changes for paired hosts and ignores invalid ones', async () => {
  const { loadHosts, saveHosts } = await import('../desktop/hosts.mjs');
  const fs = await import('node:fs');
  const os = await import('node:os');
  const path = await import('node:path');
  const paired = {
    id: 'p1',
    name: 'Studio',
    transport: 'paired',
    hostEndpointId: 'a'.repeat(64),
    addrs: ['192.0.2.10:41641'],
    relay: 'https://connect.apexdeck.ai/',
    tier: 'full',
    daemonHostId: 'daemon-a',
  };
  const sshHost = { id: 's1', name: 'SSH Box', ssh: 'me@box.example', command: 'apex-daemon', daemonHostId: 'daemon-ssh' };
  const state = { version: 1, hosts: [paired, sshHost], last: 'local' };

  // Moving from connect.apexdeck.ai to a self-hosted relay updates and canonicalizes relay.
  const moved = mod.bindHostIdentity(state, 'p1', { ...welcome, relay: 'https://Relay.SelfHosted.Example:8443' });
  assert.equal(moved.hosts[0].relay, 'https://relay.selfhosted.example:8443/');
  assert.equal(state.hosts[0].relay, 'https://connect.apexdeck.ai/', 'does not mutate input state');

  // Legacy paired host (no relay saved) learns the upgraded host's relay.
  const legacy = { ...state, hosts: [{ ...paired, relay: undefined }, sshHost] };
  const migrated = mod.bindHostIdentity(legacy, 'p1', { ...welcome, relay: 'https://connect.apexdeck.ai/' });
  assert.equal(migrated.hosts[0].relay, 'https://connect.apexdeck.ai/');

  // Invalid or unsafe relay URLs in welcome leave the saved relay untouched.
  for (const badRelay of ['http://insecure.example/', 'https://127.0.0.1:8443/', 'https://localhost/', 'not-a-url', '', null, 42]) {
    const kept = mod.bindHostIdentity(moved, 'p1', { ...welcome, relay: badRelay });
    assert.equal(kept.hosts[0].relay, 'https://relay.selfhosted.example:8443/', `bad relay ${JSON.stringify(badRelay)} must be ignored`);
  }

  // SSH hosts never pick up a relay field from welcome.
  const sshBound = mod.bindHostIdentity(state, 's1', { ...welcome, host_id: 'daemon-ssh', relay: 'https://relay.selfhosted.example/' });
  assert.equal(sshBound.hosts[1].relay, undefined);

  // Persisted hosts.json with the updated relay reloads cleanly through loadHosts.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'desktop-relay-bind-'));
  try {
    const file = path.join(dir, 'hosts.json');
    saveHosts(file, moved);
    const loaded = loadHosts(file);
    assert.deepEqual(loaded.warnings, []);
    assert.equal(loaded.state.hosts[0].relay, 'https://relay.selfhosted.example:8443/');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
test('only a persisted accepted welcome unlocks commands',async()=>{
  assert.equal(typeof mod.verifiedLink,'function');
  let incoming;const sent=[];const heard=[];let accepted=false;
  const link=await mod.verifiedLink({open:async handlers=>{incoming=handlers;return {send:l=>sent.push(JSON.parse(l)),close(){}};},handlers:{onLine:l=>heard.push(JSON.parse(l)),onClose(){}},accept:()=>{accepted=true;}});
  link.send(JSON.stringify({id:1,cmd:'room_post'}));assert.equal(sent.length,0);
  link.send(JSON.stringify({id:2,cmd:'hello'}));incoming.onLine(JSON.stringify({id:2,ok:welcome}));
  assert.equal(accepted,true);assert.equal(heard[0].ok.host_id,'daemon-a');
  link.send(JSON.stringify({id:3,cmd:'room_post'}));assert.equal(sent.at(-1).id,3);
});

test('cancelling verification closes an SSH link that opens later without sending hello', async () => {
  const controller = new AbortController();
  let openLink;
  const verification = mod.probeWelcome(() => new Promise(resolve => { openLink = resolve; }), { signal: controller.signal });
  await Promise.resolve();
  controller.abort();
  await assert.rejects(verification, /cancelled/);
  let closed = false;
  openLink({ send() { assert.fail('cancelled verification sent hello'); }, close() { closed = true; } });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(closed, true);
});

const hostsState = () => ({ version: 1, hosts: [
  { id: 'at', name: 'AT', ssh: 'l1@apex-terminal', command: 'apex-daemon', daemonHostId: 'd-at' },
  { id: 'hz', name: 'HZ', ssh: 'root@hz', command: '/root/.cargo/bin/apex-daemon', daemonHostId: 'd-hz' }] });
const before = (s, id) => { const h = s.hosts.find((x) => x.id === id); return { name: h.name, ssh: h.ssh, command: h.command }; };

test('a probe says hello only, returns the welcome and always closes', async () => {
  const sent = []; let closed = false;
  const got = await mod.probeWelcome(async ({ onLine }) => ({
    send(line) { sent.push(JSON.parse(line)); onLine(JSON.stringify({ id: 0, ok: { host_id: 'd-at', protocol: 1, version: '0.5.1' } })); },
    close() { closed = true; },
  }));
  assert.deepEqual(sent.map((f) => f.cmd), ['hello']);
  assert.equal(got.host_id, 'd-at');
  assert.equal(closed, true);
  let shut = false;
  await assert.rejects(mod.probeWelcome(async ({ onClose }) => ({ send() { onClose('Permission denied (publickey).'); }, close() { shut = true; } })), /Permission denied/);
  assert.equal(shut, true);
  await assert.rejects(mod.probeWelcome(async () => ({ send() {}, close() {} }), { timeoutMs: 20 }), /timed out/);
  await assert.rejects(mod.probeWelcome(async ({ onLine }) => ({ send() { onLine(JSON.stringify({ id: 0, err: 'protocol 2 required' })); }, close() {} })), /protocol 2/);
  await assert.rejects(mod.probeWelcome(async () => { throw new Error('There is no ssh on this Mac.'); }), /no ssh/);
});

test('a new address saves only when it reaches the same machine', () => {
  const s = hostsState();
  const next = mod.applyHostUpdate(s, 'at', { name: 'AT', ssh: 'l1@203.0.113.24', command: 'apex-daemon' }, { before: before(s, 'at'), probed: { host_id: 'd-at' } });
  assert.equal(next.hosts[0].ssh, 'l1@203.0.113.24');
  assert.equal(next.hosts[0].daemonHostId, 'd-at');
  assert.equal(s.hosts[0].ssh, 'l1@apex-terminal', 'the saved state is not changed in place');
  assert.throws(() => mod.applyHostUpdate(s, 'at', { name: 'AT', ssh: 'l1@other', command: 'apex-daemon' }, { before: before(s, 'at'), probed: { host_id: 'd-new' } }), (e) => e.code === 'different' && /different machine/.test(e.message));
  assert.throws(() => mod.applyHostUpdate(s, 'at', { name: 'AT', ssh: 'root@hz', command: 'apex-daemon' }, { before: before(s, 'at'), probed: { host_id: 'd-hz' } }), (e) => e.code === 'known' && /HZ/.test(e.message));
  const unbound = { ...s, hosts: [{ ...s.hosts[0], daemonHostId: undefined }, s.hosts[1]] };
  assert.equal(mod.applyHostUpdate(unbound, 'at', { name: 'AT', ssh: 'l1@x', command: 'apex-daemon' }, { before: before(unbound, 'at'), probed: { host_id: 'd-first' } }).hosts[0].daemonHostId, 'd-first');
});

test('Save keeps the daemon command, and a rename needs no probe', () => {
  const s = hostsState();
  const next = mod.applyHostUpdate(s, 'hz', { name: 'Hetzner-EU', ssh: 'root@hz', command: '/root/.cargo/bin/apex-daemon' }, { before: before(s, 'hz'), probed: null });
  assert.equal(next.hosts[1].command, '/root/.cargo/bin/apex-daemon');
  assert.equal(next.hosts[1].name, 'Hetzner-EU');
  assert.equal(next.hosts[1].daemonHostId, 'd-hz');
  assert.throws(() => mod.applyHostUpdate(s, 'hz', { name: 'HZ', ssh: 'root@new', command: 'apex-daemon' }, { before: before(s, 'hz'), probed: null }), (e) => e.code === 'unreachable');
  assert.throws(() => mod.applyHostUpdate(s, 'hz', { name: 'HZ', ssh: 'root@hz', command: 'rm -rf /' }, { before: before(s, 'hz'), probed: null }), (e) => e.code === 'invalid');
});

test('a commit after a slow probe re-checks names, removal and concurrent edits', () => {
  const s = hostsState(); const was = before(s, 'at');
  const renamed = { ...s, hosts: s.hosts.map((h) => (h.id === 'hz' ? { ...h, name: 'Apex' } : h)) };
  assert.throws(() => mod.applyHostUpdate(renamed, 'at', { name: 'Apex', ssh: 'l1@203.0.113.24', command: 'apex-daemon' }, { before: was, probed: { host_id: 'd-at' } }), (e) => e.code === 'invalid' && /already a host called Apex/.test(e.message));
  const removed = { ...s, hosts: s.hosts.filter((h) => h.id !== 'at') };
  assert.throws(() => mod.applyHostUpdate(removed, 'at', { name: 'AT', ssh: 'l1@x', command: 'apex-daemon' }, { before: was, probed: { host_id: 'd-at' } }), (e) => e.code === 'changed');
  const edited = { ...s, hosts: s.hosts.map((h) => (h.id === 'at' ? { ...h, ssh: 'l1@elsewhere' } : h)) };
  assert.throws(() => mod.applyHostUpdate(edited, 'at', { name: 'AT', ssh: 'l1@x', command: 'apex-daemon' }, { before: was, probed: { host_id: 'd-at' } }), (e) => e.code === 'changed');
  const rebound = { ...s, hosts: s.hosts.map((h) => (h.id === 'hz' ? { ...h, daemonHostId: 'd-at2' } : h)) };
  assert.throws(() => mod.applyHostUpdate(rebound, 'at', { name: 'AT', ssh: 'l1@x', command: 'apex-daemon' }, { before: was, probed: { host_id: 'd-at2' } }), (e) => e.code === 'known');
});
