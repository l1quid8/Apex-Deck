import assert from 'node:assert/strict';
import test from 'node:test';
import { createMachineService } from '../desktop/machineService.mjs';
import { machineLink } from '../desktop/machineLink.mjs';
import { createTextEditSelection } from '../desktop/textEditSelection.mjs';
import { protectedCommands } from '../desktop/provenance.mjs';

const route = { ownerId: 'owner', assistantId: 'asst-3', routeId: 'paired', hostId: 'mac',
  hostEndpointId: 'a'.repeat(64), grantId: 'synthetic-grant-id' };
const ids = { taskId: 't-3', attemptId: 't-3-op-1', actionId: 't-3:sha256:' + 'b'.repeat(64) };
const text = 'Synthetic excerpt';
const feature = 'alfred_selection_v1';

function fixture() {
  const f = {
    mode: 'ready', available: true, paired: true, endpoint: route.hostEndpointId,
    result: text, localId: route.hostId, lease: 30_000, offered: true, step: { kind: 'textEdit' },
    remoteRequests: [], reviews: [], states: [], journal: [], localCalls: [],
    saved: { ...route, enabled: true, linked: true, folder: { root: 'never-read', identity: 'unused' } },
  };
  let queued;
  const local = createTextEditSelection({
    attest: async frame => ({ ...frame, protected: true }),
    open: async ({ onLine }) => ({
      close() { f.closes = (f.closes ?? 0) + 1; },
      send(line) {
        const { id, cmd, args, protected: signed } = JSON.parse(line);
        const reply = ok => onLine(JSON.stringify({ id, ok }));
        if (cmd === 'hello') return reply({ protocol: 1, host_id: f.localId, capabilities: f.localOld ? [] : [feature] });
        assert.equal(cmd, 'alfred_selection');
        assert.equal(signed, true);
        f.localCalls.push(args.request.kind);
        if (args.request.kind === 'check') return reply({ available: f.available });
        f.reviews.push(args.request.scope);
        f.allow = () => reply({ text: f.result });
        if (f.hold) f.opened();
        else f.allow();
      },
    }),
  });
  const open = async ({ onLine, onClose }) => ({
    close() {},
    send(line) {
      const { id, cmd, args } = JSON.parse(line);
      const reply = ok => onLine(JSON.stringify({ id, ok }));
      if (cmd === 'hello') return reply({ protocol: 1, host_id: route.ownerId, access: { tier: 'full' },
        capabilities: ['alfred_machine_v2', ...f.paired ? [feature] : []] });
      assert.equal(cmd, 'personal_machine_service');
      assert.equal(args.grantId, route.grantId);
      assert.equal(args.assistantId, route.assistantId);
      assert.equal(args.hostId, route.hostId);
      const r = args.request;
      f.remoteRequests.push(r);
      if (r.kind === 'review') return reply({ kind: 'review', name: 'My\nAlfred', allowed: true, existing: true, linked: true });
      if (r.kind === 'poll') return reply({ kind: 'idle' });
      if (r.kind === 'pollTextEdit') return reply(f.offered ? { kind: 'reserved', ...ids, deadlineAt: 30_000, step: f.step } : { kind: 'idle' });
      for (const [key, value] of Object.entries(ids)) assert.equal(r[key], value);
      if (r.kind === 'start') return reply({ kind: 'started', deadlineAt: 30_000, leaseMs: f.lease });
      if (r.kind === 'progress') return reply(f.revoked ? { kind: 'discarded' } :
        { kind: 'started', deadlineAt: f.extended ? 90_000 : 30_000, leaseMs: f.lease });
      assert.equal(r.kind, 'result');
      if (f.drop) return onClose('reply dropped');
      return reply({ kind: 'accepted' });
    },
  });
  f.service = createMachineService({
    name: 'Mac', localId: async () => route.hostId, availability: () => f.mode,
    route: () => ({ name: 'My server', transport: 'paired', tier: 'full', daemonHostId: route.ownerId, hostEndpointId: f.endpoint }),
    connect: (_, signal) => machineLink({ open, signal, ownerId: route.ownerId }),
    changed: (_, state) => f.states.push(state), schedule: next => { queued = next; },
    store: { load: () => f.saved, save: value => { f.journal.push(value); f.saved = value; } },
    selection: local, execute: () => assert.fail('must never invoke folder machinery'),
  });
  f.service.power();
  f.tick = () => queued();
  f.outcomes = () => f.remoteRequests.filter(r => r.kind === 'result').map(r => r.outcome);
  return f;
}

test('a paired request binds the attested local scope, checks the same lease before sending and keeps content out of the journal', async () => {
  assert.ok(protectedCommands.has('alfred_selection'));
  const f = fixture();
  await f.tick();
  assert.deepEqual(f.localCalls, ['check','review']);
  assert.ok(f.states.includes('reviewing'));
  const { leaseMs, ...scope } = f.reviews[0];
  assert.ok(leaseMs > 0 && leaseMs <= 30_000);
  const { routeId, ...expected } = route;
  assert.deepEqual(scope, { ...expected, ...ids, ownerName: 'My server', assistantName:'My Alfred' });
  assert.deepEqual(f.remoteRequests.map(r => r.kind), ['review','pollTextEdit','start','review','progress','result']);
  assert.deepEqual(f.outcomes(), [{ kind: 'selection', text }]);
  assert.ok(!JSON.stringify(f.journal).includes(text));
  assert.deepEqual(f.saved.pending, null);
  f.service.shutdown();
});

test('an older host or helper, disabled access, another Mac or extra parameters cannot open the selection panel', async () => {
  for (const change of [{ paired: false },{ localOld: true },{ available: false },{ localId: 'elsewhere' },{ step: { kind:'textEdit', command:'launch' } }]) {
    const f = Object.assign(fixture(),change);
    await f.tick();
    assert.equal(f.reviews.length,0);
    assert.deepEqual(f.outcomes(),[]);
    f.service.shutdown();
  }
});

test('Stop, lock, another route, lost approval, lease substitution and expiry all discard the pending review', async () => {
  for (const stop of ['stop','lock','changed','revoked','extended','expired']) {
    const f = fixture();
    f.hold = true;
    if (stop === 'expired') f.lease = 100;
    const panel = new Promise(resolve => { f.opened = resolve; });
    const running = f.tick();
    await panel;
    assert.equal(f.outcomes().length,0);
    if (stop === 'stop') f.service.stopSelection();
    if (stop === 'lock') { f.mode = 'locked'; f.service.power(); }
    if (stop === 'changed') f.endpoint = 'c'.repeat(64);
    if (stop === 'revoked') f.revoked = true;
    if (stop === 'extended') f.extended = true;
    if (stop !== 'expired') f.allow();
    await running;
    f.allow();
    assert.ok(!JSON.stringify(f.remoteRequests).includes(text),stop);
    assert.ok(!JSON.stringify(f.journal).includes(text),stop);
    if (!['lock','changed'].includes(stop)) assert.deepEqual(f.outcomes(),[{ kind:'stopped' }],stop);
    f.service.shutdown();
  }
});

test('invalid local results or an interrupted delivery never reopen a prior approval', async () => {
  for (const value of ['', 'ø'.repeat(257), 'text\u202e', 'text\u2028']) {
    const f=Object.assign(fixture(), { result:value });
    await f.tick();
    assert.deepEqual(f.outcomes(),[{ kind:'stopped' }]);
    f.service.shutdown();
  }
  const f=Object.assign(fixture(), { drop:true });
  await f.tick();
  assert.equal(f.saved.pending.selection,true);
  f.drop=false;
  await f.tick();
  assert.equal(f.reviews.length,1);
  assert.deepEqual(f.outcomes(),[{ kind:'selection',text },{ kind:'stopped' }]);
  assert.ok(!JSON.stringify(f.journal).includes(text));
  f.service.shutdown();
});
