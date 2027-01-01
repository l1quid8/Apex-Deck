import test from 'node:test';
import assert from 'node:assert/strict';
import { DaemonClient, LOST } from '../src/daemon/client.ts';
import { daemonTransport } from '../src/daemon/transport.ts';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { performMove, watchActivationReceipts } from '../src/alfred/transfer.ts';

const tick = async () => { for (let i = 0; i < 5; i++) await new Promise(r => setImmediate(r)); };

/** Timers the test moves by hand. */
function fakeTimers() {
  let now = 1000; let next = 1; const pending = new Map();
  return {
    now: () => now,
    setTimeout(fn, ms) { const id = next++; pending.set(id, { fn, at: now + ms }); return id; },
    clearTimeout(id) { pending.delete(id); },
    pending: () => [...pending.values()].map(p => p.at - now),
    advance(ms) {
      now += ms;
      for (const [id, p] of [...pending]) if (p.at <= now) { pending.delete(id); p.fn(); }
    },
  };
}

/** Links the test plays the daemon on. `fail` makes the next connect reject. */
function fakeDaemon() {
  const links = [];
  const daemon = {
    links,
    fail: null,
    last: () => links.at(-1),
    connect: async () => {
      if (daemon.fail) { const why = daemon.fail; daemon.fail = null; throw new Error(why); }
      let lineCb = () => {}; let closeCb = () => {};
      const link = {
        sent: [], closed: false,
        send(line) { this.sent.push(JSON.parse(line)); },
        close() { this.closed = true; },
        onLine(cb) { lineCb = cb; },
        onClose(cb) { closeCb = cb; },
        receive(frame) { lineCb(typeof frame === 'string' ? frame : JSON.stringify(frame)); },
        drop(reason) { closeCb(reason); },
      };
      links.push(link);
      return link;
    },
  };
  return daemon;
}

const welcome = (over = {}) => ({ host_id: 'h1', boot_id: 'b1', protocol: 1, last_seq: 10, resumed: false, ...over });

/** A client past its first welcome. */
async function connected({ welcomeFields, ...options } = {}) {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers, ...options });
  const statuses = []; client.onStatus(s => statuses.push(s));
  const started = client.start();
  await tick();
  const hello = daemon.last().sent[0];
  daemon.last().receive({ id: hello.id, ok: welcome(welcomeFields) });
  const w = await started;
  return { daemon, timers, client, statuses, welcome: w };
}

test('start says hello first, sends nothing else until the welcome, and resolves with it', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers });
  const statuses = []; client.onStatus(s => statuses.push(s));
  assert.deepEqual(statuses, [{ kind: 'connecting' }]);
  const started = client.start();
  await tick();
  const link = daemon.last();
  assert.equal(link.sent.length, 1);
  assert.equal(link.sent[0].cmd, 'hello');
  assert.deepEqual(link.sent[0].args, { protocol: 1 });
  const early = client.call('session_load').catch(e => e.message);
  await tick();
  assert.equal(link.sent.length, 1, 'nothing goes out before the welcome');
  assert.equal(await early, 'Not connected to the host.');
  link.receive({ id: link.sent[0].id, ok: welcome() });
  assert.deepEqual(await started, welcome());
  assert.deepEqual(statuses.at(-1), { kind: 'connected', hostId: 'h1' });
});

test('each new session queries trusted client capabilities before hello and never carries a stale reconnect claim', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  let available = { generated_ui: { protocolVersion: 1, adapterVersion: 'open-intelligent-ui-8391a94-deck-1', securityPolicyVersion: 'generated-ui-deny-all-1', electronVersion: '44.5.1', chromiumVersion: '152.0.7977.130', platform: 'darwin', arch: 'arm64' } };
  const client = new DaemonClient(daemon.connect, { timers, clientCapabilities: async () => available });
  const started = client.start(); await tick();
  const first = daemon.last();
  assert.deepEqual(first.sent[0].args.client_capabilities, available);
  first.receive({ id: first.sent[0].id, ok: welcome() }); await started;
  available = undefined;
  first.drop('gone'); timers.advance(1000); await tick();
  assert.equal(Object.hasOwn(daemon.last().sent[0].args, 'client_capabilities'), false);
  client.close();
});

test('a failed capability query still connects with comparison-only hello', async () => {
  const daemon = fakeDaemon(); const client = new DaemonClient(daemon.connect, {
    clientCapabilities: async () => { throw new Error('runtime unavailable'); },
  });
  const started = client.start(); await tick();
  const link = daemon.last();
  assert.deepEqual(link.sent[0].args, { protocol: 1 });
  link.receive({ id: link.sent[0].id, ok: welcome() }); await started; client.close();
});

test('an unavailable trusted capability query cannot hold ordinary chat connection open forever', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers, clientCapabilities: () => new Promise(() => {}) });
  const started = client.start(); await tick();
  assert.equal(daemon.last().sent.length, 0);
  timers.advance(2000); await tick();
  const link = daemon.last();
  assert.deepEqual(link.sent[0]?.args, { protocol: 1 });
  link.receive({ id: link.sent[0].id, ok: welcome() }); await started; client.close();
});

test('calls carry increasing ids and are answered by id, in any order', async () => {
  const { daemon, client } = await connected();
  const link = daemon.last();
  const a = client.call('room_post', { id: 't', text: 'hi' });
  const b = client.call('session_load');
  const c = client.call('room_stop', { id: 't' });
  const [ra, rb, rc] = link.sent.slice(1);
  assert.deepEqual(ra, { id: ra.id, cmd: 'room_post', args: { id: 't', text: 'hi' } });
  assert.deepEqual(rb, { id: rb.id, cmd: 'session_load', args: {} });
  assert.ok(ra.id < rb.id && rb.id < rc.id);
  link.receive({ id: rc.id, err: 'no such room' });
  link.receive({ id: rb.id, ok: { version: 1 } });
  link.receive({ id: ra.id, ok: null });
  assert.equal(await a, null);
  assert.deepEqual(await b, { version: 1 });
  await assert.rejects(c, (e) => e instanceof Error && e.message === 'no such room');
});

test('transfer deadlines retire only unanswered request IDs and leave unrelated requests alone', async t => {
  const { daemon, client, timers, statuses } = await connected();
  t.after(() => client.close());
  const link = daemon.last();
  const transfer = step => client.call('personal_transfer', { request: { step } });
  const unrelated = client.call('session_load');
  const unrelatedId = link.sent.at(-1).id;
  for (const step of ['locations', 'inspect', 'inspectRoute', 'activationReceipt', 'acknowledgeActivation', 'returnReceipt', 'acknowledgeReturn',
    'offer', 'stage', 'readPiece', 'acceptPiece', 'freeze', 'prepareReturn', 'checkReturn', 'release', 'restore']) {
    const first = transfer(step);
    const id = link.sent.at(-1).id;
    assert.deepEqual(timers.pending(), [30_000], step);
    const expired = assert.rejects(first, /did not answer in time/i);
    timers.advance(30_000);
    await expired;
    const retry = transfer(step);
    link.receive({ id, ok: 'late' });
    link.receive({ id: link.sent.at(-1).id, ok: 'current' });
    assert.equal(await retry, 'current');
    assert.deepEqual(timers.pending(), []);
  }
  link.receive({ id: unrelatedId, ok: 'unrelated' });
  assert.equal(await unrelated, 'unrelated');
  assert.equal(statuses.at(-1).kind, 'connected');
});

test('the dialog verifies the saved move after cleanup finishes but the activation reply never arrives', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const capabilities = ['alfred_agent_location_v1', 'alfred_return_preview_v1', 'alfred_paired_setup_v1'];
  const { daemon, client, timers } = await connected({ welcomeFields: { capabilities } });
  t.after(() => client.close());
  const link = daemon.last();
  const route = { sourceHostId: 'desktop', sourceEndpointId: 'local-key', sourceAssistantId: 'agent',
    destinationHostId: 'h1', destinationEndpointId: 'remote-key', clientEndpointId: 'client' };
  const targetId = 'alfred-one';
  const approval = { route, phase: 'frozen', attempt: 'one', digest: 'original' };
  const source = { role: 'source', approval, targetId, proof: { body: 'freeze' } };
  const destination = { role: 'destination', approval: { ...approval, phase: 'staged' }, targetId };
  const active = { ...destination, approval: { ...approval, phase: 'active', digest: 'updated' } };
  const receipt = { body: 'saved', signature: 'signed', count: 0 };
  let folded = false;
  const local = {
    supports: cap => capabilities.includes(cap),
    async call(cmd, { request }) {
      if (request.step === 'locations') return { hostId: 'desktop', endpointId: 'local-key',
        pending: folded ? [] : [{ route, targetId, needsReceipt: true }] };
      if (request.step === 'inspectRoute') return folded ? { ...source, proof: null } : source;
      assert.deepEqual(request, { step: 'acknowledgeActivation', approval, active: receipt });
      folded = true;
    },
  };
  const remote = daemonTransport(client);
  for (const [backend, hostId] of [[local, 'desktop'], [remote, 'h1']]) {
    backend.host = { connection: hostConnectionStore(hostId, hostId) };
    backend.host.connection.setStatus({ kind: 'connected', hostId });
  }
  const backend = id => id === 'local' ? local : remote;
  const hosts = [{ id: 'server', remote: true, transport: 'paired', tier: 'full',
    daemonHostId: 'h1', hostEndpointId: 'remote-key' }];
  const live = () => ({ hosts, backend });
  t.after(watchActivationReceipts(live(), id => backend(id).host.connection));
  const move = { source, destination, selected: route, sourceBackend: local, destinationBackend: remote };
  const result = performMove(live, move, 'activate', [], () => {});
  const settled = result.then(value => value, error => error);
  await tick();
  const [, scan, activation, proof] = link.sent;
  assert.equal(activation.args.request.step, 'activate');
  assert.equal(proof.args.request.step, 'activationReceipt');
  link.receive({ id: scan.id, ok: { hostId: 'h1', endpointId: 'remote-key', clientEndpointId: 'client', pending: [] } });
  link.receive({ id: proof.id, ok: receipt });
  await tick();
  assert.equal(folded, true);
  timers.advance(30_000);
  await tick();
  const check = link.sent.at(-1);
  assert.deepEqual(check.args.request, { step: 'inspectRoute', route });
  link.receive({ id: activation.id, ok: destination });
  link.receive({ id: check.id, ok: active });
  await tick();
  const next = await Promise.race([settled, 'still waiting']);
  assert.deepEqual(next.destination, active);
  assert.equal(next.source.proof, null);
  assert.equal(link.sent.filter(frame => frame.args.request?.step === 'activate').length, 1);
  assert.deepEqual(timers.pending(), []);
});

test('a timed out restore checks the paired source and relays only its saved receipt to this computer', async t => {
  const capabilities = ['alfred_agent_location_v1', 'alfred_return_preview_v1', 'alfred_paired_setup_v1'];
  const { daemon, client, timers } = await connected({ welcomeFields: { capabilities } });
  t.after(() => client.close());
  const link = daemon.last();
  const route = { sourceHostId:'h1', sourceEndpointId:'remote-key', sourceAssistantId:'agent',
    destinationHostId:'desktop', destinationEndpointId:'local-key', clientEndpointId:'client', controller:'destination' };
  const targetId = 'alfred-one';
  const approval = { route, phase:'frozen', attempt:'one', revision:3, digest:'original' };
  const source = { role:'source', approval, targetId };
  const destination = { role:'destination', targetId, approval:{...approval, phase:'released', digest:'returned'},
    proof:{body:'release', signature:'signed', count:0} };
  const receipt = {body:'restored',signature:'saved',count:0};
  const requests = [];
  const local = {
    supports: cap => capabilities.includes(cap),
    async call(cmd,args) {
      requests.push(args);
      if (args.request.step === 'inspectRoute') return destination;
    },
  };
  const remote = daemonTransport(client);
  for (const [backend,hostId] of [[local,'desktop'],[remote,'h1']]) {
    backend.host = { connection:hostConnectionStore(hostId,hostId) };
    backend.host.connection.setStatus({kind:'connected',hostId});
  }
  const hosts = [{id:'pc',remote:true,transport:'paired',tier:'full',daemonHostId:'h1',hostEndpointId:'remote-key'}];
  const live = () => ({hosts,backend:id=>id === 'local' ? local : remote});
  const move = {source,destination,selected:route,sourceBackend:remote,destinationBackend:local};
  const result = performMove(live,move,'restore',[],()=>{}).catch(error=>error);
  await tick();
  const restore = link.sent.at(-1);
  assert.equal(restore.args.request.step,'restore');
  timers.advance(30_000);
  await tick();
  const check = link.sent.at(-1);
  assert.deepEqual(check.args,{expectedHostId:'h1',request:{step:'inspectRoute',route}});
  link.receive({id:restore.id, ok:source});
  link.receive({id:check.id, ok:{...source, approval:{...approval,phase:'restored',revision:4},proof:receipt}});
  await tick();
  const saved = await Promise.race([result,'still waiting']);
  assert.equal(saved.source.approval.phase,'restored');
  assert.deepEqual(requests,[{request:{step:'inspectRoute',route}},
    {request:{step:'acknowledgeReturn',approval:destination.approval,restored:receipt}}]);
  assert.deepEqual(link.sent.slice(1).map(frame=>frame.args.request.step),['restore','inspectRoute']);
  assert.deepEqual(timers.pending(),[]);
});

test('an older paired source retries inspection after a later move temporarily blocks return cleanup', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const capabilities = ['alfred_agent_location_v1', 'alfred_return_preview_v1', 'alfred_paired_setup_v1'];
  const { daemon, client } = await connected({ welcomeFields: { capabilities } });
  t.after(() => client.close());
  const link = daemon.last();
  const route = { sourceHostId:'h1', sourceEndpointId:'remote-key', sourceAssistantId:'agent',
    destinationHostId:'desktop', destinationEndpointId:'local-key', clientEndpointId:'client', controller:'destination' };
  const visit = {route, targetId:'alfred-one', revision:3, digest:'returned'};
  const approval = {route, phase:'released', attempt:'one', revision:3, digest:'returned'};
  const restored = {body:'restored',signature:'saved',count:0};
  const sent = [];
  const local = {
    supports: cap => cap === 'alfred_return_receipt_v1' || capabilities.includes(cap),
    async call(cmd,{request}) {
      if (request.step === 'locations') return {hostId:'desktop',endpointId:'local-key',pending:[],returnReceipts:[visit]};
      if (request.step === 'inspectRoute') return {role:'destination',targetId:visit.targetId,approval,proof:{body:'release'}};
      sent.push(request);
    },
  };
  const remote = daemonTransport(client);
  for (const [machine,hostId] of [[local,'desktop'],[remote,'h1']]) {
    machine.host = {connection:hostConnectionStore(hostId,hostId)};
    machine.host.connection.setStatus({kind:'connected',hostId});
  }
  const backend = id => id === 'local' ? local : remote;
  const hosts = [{id:'pc',remote:true,transport:'paired',tier:'full',daemonHostId:'h1',hostEndpointId:'remote-key'}];
  t.after(watchActivationReceipts({hosts,backend},id=>backend(id).host.connection));
  await tick();
  const [,scan,first] = link.sent;
  assert.equal(scan.args.request.step,'locations');
  link.receive({id:scan.id,ok:{hostId:'h1',endpointId:'remote-key',clientEndpointId:'client',pending:[]}});
  assert.deepEqual(first.args,{expectedHostId:'h1',request:{step:'inspectRoute',route}});
  link.receive({id:first.id,err:'Resume the existing move for this agent first.'});
  await tick();
  assert.deepEqual(sent,[]);
  t.mock.timers.tick(1000);
  await tick();
  const retry = link.sent.at(-1);
  assert.notEqual(retry.id,first.id);
  assert.deepEqual(retry.args,first.args);
  link.receive({id:retry.id,ok:{role:'source',targetId:visit.targetId,proof:restored,
    approval:{...approval,phase:'restored',revision:4}}});
  await tick();
  assert.deepEqual(sent,[{step:'acknowledgeReturn',approval,restored}]);
  assert.deepEqual(link.sent.slice(1).map(frame=>frame.args.request.step),['locations','inspectRoute','inspectRoute']);
});

test('a missing activation receipt on a live link retries the same frozen move without replaying activation', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const capabilities = ['alfred_agent_location_v1', 'alfred_return_preview_v1', 'alfred_paired_setup_v1'];
  const { daemon, client, timers } = await connected({ welcomeFields: { capabilities } });
  t.after(() => client.close());
  const link = daemon.last();
  const route = {
    sourceHostId: 'desktop', sourceEndpointId: 'local-key', sourceAssistantId: 'agent',
    destinationHostId: 'h1', destinationEndpointId: 'remote-key', clientEndpointId: 'client',
  };
  const approval = { route, phase: 'frozen', attempt: 'one' };
  const targetId = 'alfred-one';
  const localSteps = [], folded = [];
  const local = {
    supports: cap => capabilities.includes(cap),
    async call(cmd, { request }) {
      localSteps.push(request.step);
      if (request.step === 'locations') return { hostId: 'desktop', endpointId: 'local-key',
        pending: [{ route, targetId, needsReceipt: true }] };
      if (request.step === 'inspectRoute') return { role: 'source', approval, targetId, proof: {} };
      folded.push(request);
    },
  };
  const remote = daemonTransport(client);
  for (const [backend, hostId] of [[local, 'desktop'], [remote, 'h1']]) {
    backend.host = { connection: hostConnectionStore(hostId, hostId) };
    backend.host.connection.setStatus({ kind: 'connected', hostId });
  }
  const backend = id => id === 'local' ? local : remote;
  const hosts = [{ id: 'server', remote: true, transport: 'paired', tier: 'full',
    daemonHostId: 'h1', hostEndpointId: 'remote-key' }];
  t.after(watchActivationReceipts({ hosts, backend }, id => backend(id).host.connection));
  await tick();
  const [, scan, first] = link.sent;
  assert.equal(scan.args.request.step, 'locations');
  link.receive({ id: scan.id, ok: { hostId: 'h1', endpointId: 'remote-key', clientEndpointId: 'client', pending: [] } });
  assert.deepEqual(first.args, { expectedHostId: 'h1', request: { step: 'activationReceipt', approval } });
  await tick();
  timers.advance(30_000);
  await tick();
  t.mock.timers.tick(1000);
  await tick();
  const retry = link.sent.at(-1);
  assert.notEqual(retry.id, first.id);
  assert.deepEqual(retry.args, first.args);
  const active = { body: 'proof', signature: 'current', count: 0 };
  link.receive({ id: first.id, ok: { ...active, signature: 'late' } });
  await tick();
  assert.deepEqual(folded, []);
  link.receive({ id: retry.id, ok: active });
  await tick();
  t.mock.timers.tick(600_000);
  await tick();
  assert.deepEqual(folded, [{ step: 'acknowledgeActivation', approval, active }]);
  assert.deepEqual(localSteps, ['locations', 'inspectRoute', 'locations', 'inspectRoute', 'acknowledgeActivation']);
  assert.equal(link.sent.length, 4);
});

const checkedSend = { expectedHostId: 'h1', assistantId: 'a', requestId: 'r', afterEvent: 1, text: 'hello' };

test('only the unanswered checked send expires and its late reply cannot settle a retry', async () => {
  const { daemon, client, timers, statuses } = await connected();
  const link = daemon.last();
  const first = client.call('personal_send_checked', checkedSend);
  const other = client.call('session_load');
  const [original, unrelated] = link.sent.slice(1);
  assert.deepEqual(timers.pending(), [30_000]);
  const expired = assert.rejects(first, { message: LOST });
  timers.advance(30_000);
  await expired;
  assert.equal(statuses.at(-1).kind, 'connected');
  const retry = client.call('personal_send_checked', checkedSend);
  const next = link.sent.at(-1);
  link.receive({ id: original.id, ok: 'late' });
  link.receive({ id: next.id, ok: 'confirmed' });
  link.receive({ id: unrelated.id, ok: 'unaffected' });
  assert.equal(await retry, 'confirmed');
  assert.equal(await other, 'unaffected');
  assert.deepEqual(timers.pending(), []);
});

for (const saved of [false, true]) test(`after a live link timeout Alfred ${saved ? 'recognizes a saved send' : 'retries the original request'}`, async t => {
  const { daemon, timers, client } = await connected({ welcomeFields: { capabilities: ['alfred_delivery_v1', 'assistant_live_context_v1'] } });
  t.after(() => client.close());
  const link = daemon.last(), data = new Map(), connection = hostConnectionStore('paired', 'VPS');
  client.onStatus(connection.setStatus);
  const backend = { ...daemonTransport(client), host: { id: 'paired', connection } };
  let thread = 'original';
  const collection = new PersonalAssistantsCollection({
    hosts: [{ id: 'paired', name: 'VPS', remote: true, transport: 'paired' }],
    hostBackend: () => backend, offlineHost: () => connection.get().status.kind !== 'connected',
    deviceStorage: { getItem: k => data.get(k) ?? null, setItem: (k,v) => data.set(k,v), removeItem: k => data.delete(k) },
    viewContext: () => ({ hostId: 'h1', focusedThreadId: thread, openThreadIds: [thread] }),
  });
  const lane = () => collection.lane({ hostId: 'h1', assistantId: 'a' });
  const sends = () => link.sent.filter(frame => frame.cmd === 'personal_send_checked');
  const snapshot = async record => {
    const refresh = collection.refresh();
    const request = link.sent.at(-1);
    assert.equal(request.cmd, 'personal_list');
    link.receive({ id: request.id, ok: [record] });
    await refresh;
  };
  const base = { id: 'a', hostId: 'h1', name: 'Alfred', revision: 1, counters: { event: 1, message: 0 }, messages: [], events: [], tasks: [] };
  await snapshot(base);
  await lane().queueMessage('Hello');
  const [first] = sends();
  assert.equal(first.args.afterEvent, 1);
  assert.equal(first.args.viewContext.focusedThreadId, thread);
  timers.advance(29_999);
  await tick();
  assert.equal(lane().delivery.pending[0].state, 'sending');
  timers.advance(1);
  await tick();
  assert.equal(lane().delivery.pending[0].state, 'unconfirmed');
  assert.equal(connection.get().status.kind, 'connected');
  assert.equal(sends().length, 1);
  thread = 'changed';
  const eventId = 'pe-3', { requestId, text, viewContext } = first.args;
  const assistant = { ...base, revision: 3, counters: { event: 3, message: 2 },
    events: [{ id: eventId, requestId, state: 'done', source: { kind: 'human', text, viewContext } }],
    messages: [{ eventId, role: 'human', text }, { eventId, role: 'assistant', text: 'Hi' }] };
  await snapshot(saved ? assistant : { ...base, revision: 2, counters: { event: 2, message: 0 } });
  assert.equal(sends().length, saved ? 1 : 2);
  if (saved) assert.deepEqual(lane().delivery.pending, []);
  link.receive({ id: first.id, ok: { eventId, assistant } });
  await tick();
  if (!saved) {
    const retry = sends()[1];
    assert.notEqual(retry.id, first.id);
    assert.deepEqual(retry.args, first.args);
    assert.equal(lane().delivery.pending[0].state, 'sending');
    assert.deepEqual(lane().assistant.messages, []);
    link.receive({ id: retry.id, ok: { eventId, assistant } });
    await tick();
  }
  assert.deepEqual(lane().delivery.pending, []);
  assert.deepEqual(lane().assistant.messages.map(m => [m.role, m.text]), [['human', 'Hello'], ['assistant', 'Hi']]);
  assert.equal(sends().length, saved ? 1 : 2);
  assert.equal(data.size, 0);
  assert.deepEqual(timers.pending(), []);
});

test('checked sends clear deadlines on refusal, send failure and client close', async () => {
  const { daemon, client, timers } = await connected();
  const link = daemon.last();
  const refused = client.call('personal_send_checked', checkedSend);
  link.receive({ id: link.sent.at(-1).id, err: 'refused' });
  await assert.rejects(refused, { message: 'refused' });
  assert.deepEqual(timers.pending(), []);
  const send = link.send;
  link.send = () => { throw new Error('unavailable'); };
  await assert.rejects(client.call('personal_send_checked', checkedSend), { message: 'unavailable' });
  assert.deepEqual(timers.pending(), []);
  link.send = send;
  const pending = client.call('personal_send_checked', checkedSend);
  client.close();
  await assert.rejects(pending, { message: LOST });
  assert.deepEqual(timers.pending(), []);
});

test('a refusal keeps the daemon\'s reason word on the error, for callers that switch on it', async () => {
  const { daemon, client } = await connected();
  const link = daemon.last();
  const a = client.call('pair_wait', { invitation: 'x' });
  const b = client.call('room_stop', { id: 't' });
  const [ra, rb] = link.sent.slice(1);
  link.receive({ id: ra.id, err: 'This pairing code expired. Start again.', reason: 'expired' });
  link.receive({ id: rb.id, err: 'no such room' });
  await assert.rejects(a, (e) => e instanceof Error && e.message === 'This pairing code expired. Start again.' && e.reason === 'expired');
  await assert.rejects(b, (e) => e instanceof Error && e.reason === undefined);
});

test('events reach only their own listeners, and one already seen is dropped', async () => {
  const { daemon, client } = await connected();
  const rooms = []; const ptys = [];
  client.on('room-event', p => rooms.push(p));
  const off = client.on('pty-data', p => ptys.push(p));
  const link = daemon.last();
  link.receive({ seq: 11, event: 'room-event', payload: { room: 't', n: 1 } });
  link.receive({ seq: 12, event: 'pty-data', payload: { id: 'p', data: 'x' } });
  link.receive({ seq: 12, event: 'pty-data', payload: { id: 'p', data: 'again' } });
  link.receive({ seq: 9, event: 'room-event', payload: { room: 't', n: 0 } });
  off();
  link.receive({ seq: 13, event: 'pty-data', payload: { id: 'p', data: 'unheard' } });
  assert.deepEqual(rooms, [{ room: 't', n: 1 }]);
  assert.deepEqual(ptys, [{ id: 'p', data: 'x' }]);
});

test('a lost connection fails calls in flight with words, refuses new ones, and says it is reconnecting', async () => {
  const { daemon, client, statuses, timers } = await connected();
  const pending = client.call('room_post', { id: 't', text: 'hi' });
  daemon.last().drop('read ECONNRESET');
  await assert.rejects(pending, { message: 'The connection to the host was lost, so this may not have finished.' });
  await assert.rejects(client.call('session_load'), { message: 'Not connected to the host.' });
  assert.deepEqual(statuses.at(-1), { kind: 'reconnecting', attempt: 1, reason: 'read ECONNRESET', retryAt: timers.now() + 1000 });
});

test('reconnecting waits 1, 2, 4, 8, 16, then 30 s, and resumes where it left off', async () => {
  const { daemon, client, statuses, timers } = await connected();
  const heard = []; client.on('room-event', p => heard.push(p.n));
  daemon.last().receive({ seq: 11, event: 'room-event', payload: { n: 11 } });
  daemon.last().drop('gone');
  const waits = [];
  for (let attempt = 1; attempt <= 7; attempt++) {
    waits.push(timers.pending()[0]);
    const before = daemon.links.length;
    timers.advance(timers.pending()[0]);
    await tick();
    assert.equal(daemon.links.length, before + 1, `attempt ${attempt} connects`);
    if (attempt < 7) daemon.last().drop(`still gone ${attempt}`);
  }
  assert.deepEqual(waits, [1000, 2000, 4000, 8000, 16000, 30000, 30000]);
  const link = daemon.last();
  assert.deepEqual(link.sent[0].args, { protocol: 1, since: { boot_id: 'b1', seq: 11 } });
  link.receive({ id: link.sent[0].id, ok: welcome({ resumed: true, last_seq: 13 }) });
  link.receive({ seq: 11, event: 'room-event', payload: { n: 11 } });
  link.receive({ seq: 12, event: 'room-event', payload: { n: 12 } });
  link.receive({ seq: 13, event: 'room-event', payload: { n: 13 } });
  assert.deepEqual(heard, [11, 12, 13]);
  assert.deepEqual(statuses.at(-1), { kind: 'connected', hostId: 'h1' });
  // Back to the short wait after a good connection.
  link.drop('again');
  assert.equal(timers.pending()[0], 1000);
});

test('retryNow skips the wait', async () => {
  const { daemon, client, timers } = await connected();
  daemon.last().drop('gone');
  assert.equal(daemon.links.length, 1);
  client.retryNow();
  await tick();
  assert.equal(daemon.links.length, 2);
  assert.deepEqual(timers.pending(), []);
});

test('retryNow does not start a second dial while the first dial is pending', async () => {
  let finishDial;
  let attempts = 0;
  const daemon = fakeDaemon();
  const client = new DaemonClient(() => {
    attempts += 1;
    const pending = daemon.connect();
    return new Promise((resolve) => { finishDial = () => pending.then(resolve); });
  }, { timers: fakeTimers() });
  const started = client.start();
  client.retryNow();
  assert.equal(attempts, 1);

  finishDial();
  await tick();
  const link = daemon.last();
  link.receive({ id: link.sent[0].id, ok: welcome() });
  assert.equal((await started).host_id, 'h1');
  assert.equal(daemon.links.length, 1);
  client.close();
});

test('close invalidates and closes a dial that completes later', async () => {
  let finishDial;
  const daemon = fakeDaemon();
  const client = new DaemonClient(() => new Promise((resolve) => {
    daemon.connect().then((link) => { finishDial = () => resolve(link); });
  }), { timers: fakeTimers() });
  client.start();
  client.close();
  await tick();
  finishDial();
  await tick();
  assert.equal(daemon.last().closed, true);
  assert.equal(daemon.last().sent.length, 0, 'a closed client never sends hello on a late link');
});

test('a welcome that does not resume after a drop asks for a resync', async () => {
  const { daemon, statuses, timers } = await connected();
  daemon.last().drop('gone');
  timers.advance(1000);
  await tick();
  const link = daemon.last();
  link.receive({ id: link.sent[0].id, ok: welcome({ boot_id: 'b2', resumed: false }) });
  assert.deepEqual(statuses.at(-1), { kind: 'resync' });
});

test('a different protocol or a refused hello fails without retrying, until asked', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers });
  const statuses = []; client.onStatus(s => statuses.push(s));
  const started = client.start();
  await tick();
  let link = daemon.last();
  link.receive({ id: link.sent[0].id, ok: welcome({ protocol: 2 }) });
  assert.equal(statuses.at(-1).kind, 'failed');
  assert.match(statuses.at(-1).reason, /protocol 2/);
  assert.ok(link.closed);
  assert.deepEqual(timers.pending(), []);
  client.retryNow();
  await tick();
  link = daemon.last();
  assert.equal(daemon.links.length, 2);
  link.receive({ id: link.sent[0].id, err: 'this daemon speaks protocol 1; the client asked for 3' });
  assert.deepEqual(statuses.at(-1), { kind: 'failed', reason: 'this daemon speaks protocol 1; the client asked for 3' });
  assert.deepEqual(timers.pending(), []);
  client.retryNow();
  await tick();
  link = daemon.last();
  link.receive({ id: link.sent[0].id, ok: welcome() });
  assert.equal((await started).host_id, 'h1');
});

test('start keeps trying through connections that close or fail before the welcome', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers });
  const statuses = []; client.onStatus(s => statuses.push(s));
  daemon.fail = 'connect ENOENT /data/daemon.sock';
  const started = client.start();
  await tick();
  assert.deepEqual(statuses.at(-1), { kind: 'reconnecting', attempt: 1, reason: 'connect ENOENT /data/daemon.sock', retryAt: timers.now() + 1000 });
  timers.advance(1000);
  await tick();
  daemon.last().drop('Permission denied (publickey).');
  assert.deepEqual(statuses.at(-1), { kind: 'reconnecting', attempt: 2, reason: 'Permission denied (publickey).', retryAt: timers.now() + 2000 });
  timers.advance(2000);
  await tick();
  const link = daemon.last();
  assert.deepEqual(link.sent[0].args, { protocol: 1 }, 'never connected, so nothing to resume');
  link.receive({ id: link.sent[0].id, ok: welcome() });
  assert.equal((await started).boot_id, 'b1');
  assert.deepEqual(statuses.at(-1), { kind: 'connected', hostId: 'h1' });
});

test('a line that is not JSON closes the link and reconnects', async () => {
  const { daemon, statuses, timers } = await connected();
  const link = daemon.last();
  link.receive('Welcome to Ubuntu! (from ~/.bashrc)');
  assert.ok(link.closed);
  assert.equal(statuses.at(-1).kind, 'reconnecting');
  assert.equal(statuses.at(-1).reason, 'The host sent something that isn\'t part of the protocol: "Welcome to Ubuntu! (from ~/.bashrc)". A shell startup file there may be printing it.');
  // The link's own close report afterwards changes nothing.
  link.drop('closed');
  assert.equal(statuses.at(-1).attempt, 1);
  timers.advance(1000);
  await tick();
  assert.equal(daemon.links.length, 2);
});

test('a connection-level error from the daemon is the reason shown when it closes', async () => {
  const { daemon, statuses } = await connected();
  daemon.last().receive({ id: null, err: 'resync: this connection fell 9000 events behind; reconnect and reload' });
  daemon.last().drop('closed');
  assert.equal(statuses.at(-1).reason, 'resync: this connection fell 9000 events behind; reconnect and reload');
});

test('close stops everything', async () => {
  const { daemon, client, timers } = await connected();
  const pending = client.call('session_load');
  client.close();
  assert.ok(daemon.last().closed);
  await assert.rejects(pending, /may not have finished/);
  daemon.last().drop('closed');
  assert.deepEqual(timers.pending(), []);
  await assert.rejects(client.call('session_load'), { message: 'Not connected to the host.' });
});

test('the welcome tells which apex-daemon version answered; an older helper does not say', async () => {
  const fresh = async (over) => {
    const daemon = fakeDaemon(); const client = new DaemonClient(daemon.connect, { timers: fakeTimers() });
    const started = client.start(); await tick();
    assert.equal(client.helperVersion, undefined, 'unknown before any welcome');
    daemon.last().receive({ id: daemon.last().sent[0].id, ok: welcome(over) });
    await started;
    return client.helperVersion;
  };
  assert.equal(await fresh({ version: '0.5.1' }), '0.5.1');
  assert.equal(await fresh({}), null);
});

test('capabilities are optional and missing features fail with an update instruction', async () => {
  const daemon = fakeDaemon(); const legacy = new DaemonClient(daemon.connect, { timers: fakeTimers() });
  const started = legacy.start(); await tick();
  daemon.last().receive({ id: daemon.last().sent[0].id, ok: welcome({ version: '0.6.4' }) });
  await started;
  assert.equal(legacy.helperVersion, '0.6.4');
  const ordinary = legacy.call('session_load');
  daemon.last().receive({ id: daemon.last().sent.at(-1).id, ok: { version: 1 } });
  assert.deepEqual(await ordinary, { version: 1 });
  assert.throws(() => legacy.requireCapability('assistant_delegation'), /does not advertise.*assistant delegation.*Update.*reconnect/i);
  legacy.close();
});

test('checked stops, folder and project commands require full access and offline projects keep their status', async () => {
  const daemon = fakeDaemon(), timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers });
  const machine = 'alfred_machine_v2', projects = 'alfred_remote_projects_v1';
  const stop = 'alfred_reply_stop_v1', capabilities = [machine, projects, stop];
  const target = {assistantId:'one', eventId:'pe-1', requestId:'stop', expectedHostId:'owner', expectedRequestId:'voice:one'};
  const started = client.start();
  for (const [access, advertised, allowed] of [
    [undefined, capabilities, false],
    [{ tier: 'full' }, capabilities, true],
    [{ tier: 'read_only' }, capabilities, false],
    [{ tier: 'chat' }, capabilities, false],
    [{ tier: 'full' }, [], false],
  ]) {
    await tick();
    const link = daemon.last();
    link.receive({ id: link.sent[0].id, ok: welcome({ access, capabilities:advertised }) });
    await started;
    await tick();
    const transport = daemonTransport(client);
    assert.equal(client.hasCapability(machine), allowed);
    assert.equal(transport.supports(stop), allowed);
    if (!allowed) assert.throws(() => transport.call('personal_reply_cancel',target), /stop this reply/);
    assert.throws(() => transport.call('personal_reply_cancel',{...target,expectedRequestId:undefined}), /stop this reply/);
    assert.equal(transport.supports(projects), allowed);
    if (!allowed) assert.throws(() => transport.call('personal_project_request', {}), /project work/);
    link.drop('offline');
    assert.equal(client.hasCapability(machine), false);
    assert.equal(transport.supports(stop), false);
    assert.equal(transport.supports(projects), allowed);
    if (allowed) await assert.rejects(transport.call('personal_project_request', {}));
    assert.equal(link.sent.length, 1);
    timers.advance(1000);
  }
  client.close();
});

test('advertised capabilities work regardless of helper version', async () => {
  const daemon = fakeDaemon(); const client = new DaemonClient(daemon.connect, { timers: fakeTimers() });
  const started = client.start(); await tick();
  daemon.last().receive({ id: daemon.last().sent[0].id, ok: welcome({ version: '9.9.9-custom', capabilities: ['assistant_delegation'] }) });
  await started;
  assert.doesNotThrow(() => client.requireCapability('assistant_delegation'));
  client.close();
});


test('old hosts rejecting monitoring commands report an actionable compatibility error', async () => {
  const { client, daemon } = await connected();
  for (const command of ['monitor_get', 'monitor_assign', 'monitor_check_now']) {
    const pending = client.call(command, { workspaceId: 'project' });
    const check = assert.rejects(pending, /This host’s Apex Deck service does not support project monitoring.*Update.*reconnect/);
    daemon.last().receive({ id: daemon.last().sent.at(-1).id, err: `unknown variant \`${command}\`, expected one of \`session_load\`, \`session_save\`` });
    await check;
  }
  const pending = client.call('monitor_get');
  const check = assert.rejects(pending, /Permission denied/);
  daemon.last().receive({ id: daemon.last().sent.at(-1).id, err: 'Permission denied', reason: 'forbidden' });
  await check;
  client.close();
});

test('check: any answer, even a refusal, means the link works', async () => {
  const { daemon, client } = await connected();
  const asked = client.check(3000);
  const ping = daemon.last().sent.at(-1);
  assert.equal(ping.cmd, 'ping');
  daemon.last().receive({ id: ping.id, err: 'unknown variant `ping`' });
  assert.equal(await asked, 'answered');
  assert.equal(daemon.links.length, 1, 'no new link');
});

test('check: a quiet link is dropped and dialed again at once, failing what was waiting on it', async () => {
  const { daemon, timers, client, statuses } = await connected();
  const waiting = client.call('room_state', { id: 'r' });
  const asked = client.check(3000);
  timers.advance(3000);
  assert.equal(await asked, 'replaced');
  await assert.rejects(waiting, /connection to the host was lost/);
  assert.equal(daemon.links[0].closed, true);
  assert.equal(statuses.at(-1).kind, 'reconnecting');
  await tick();
  assert.equal(daemon.links.length, 2, 'dialed again without a backoff wait');
  const hello = daemon.last().sent[0];
  assert.equal(hello.cmd, 'hello');
  daemon.last().receive({ id: hello.id, ok: welcome({ resumed: true }) });
  assert.equal(statuses.at(-1).kind, 'connected');
});

test('check: with no link there is nothing to ask', async () => {
  const daemon = fakeDaemon(); const timers = fakeTimers();
  const client = new DaemonClient(daemon.connect, { timers });
  assert.equal(await client.check(3000), 'offline');
});

test('check: a link that drops while asking is not replaced twice', async () => {
  const { daemon, timers, client } = await connected();
  const asked = client.check(3000);
  daemon.last().drop('reset by peer');
  assert.equal(await asked, 'offline');
  // The check's own timer is gone: only the ordinary 1 s retry is left to dial again.
  assert.deepEqual(timers.pending(), [1000]);
  timers.advance(999);
  await tick();
  assert.equal(daemon.links.length, 1);
});
