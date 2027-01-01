import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectMove, advanceMove, availableSteps, reviewSchedule } from '../src/alfred/transfer.ts';

const route = {
  sourceHostId: 'desktop', sourceEndpointId: 'desktop-key', sourceAssistantId: 'asst-1',
  destinationHostId: 'vps', destinationEndpointId: 'vps-key', profileAssistantId: 'asst-2',
  clientEndpointId: 'paired-desktop',
};
const phases = {source: 'ready', destination: 'ready'};
function fixture() {
  const calls = [], checks = [];
  let received = 0;
  const state = { ...phases };
  const connections = { local: 'desktop', server: 'vps' };
  const hosts = [{ id: 'server', remote: true, name: 'VPS', transport: 'paired', tier: 'full', hostEndpointId: 'vps-key', daemonHostId: 'vps' }];
  const machine = (id, role) => ({
    host: { name: id, connection: {get: () => ({status: {kind: 'connected', hostId: connections[id]}})} },
    supports: cap => ['alfred_owner_transfer_v1', 'alfred_return_preview_v1'].includes(cap) || (id === 'server' && cap === 'alfred_paired_setup_v1'),
    async call(cmd, {request,expectedHostId}) {
      assert.equal(expectedHostId, role === 'destination' ? route.destinationHostId : undefined);
      assert.equal(cmd, 'personal_transfer');
      const step = request.step;
      if (step === 'prepareReturn') {
        assert.equal(role, 'destination');
        assert.equal(state.destination,'active');
        checks.push([role,step,request.index]);
        return {proof:{body:'pending copy',signature:'preview only',count:1,...(request.index == null ? {} : {part:'encoded'})}};
      }
      if (step === 'acceptPiece' && state.destination === 'active') {
        assert.equal(role,'source');
        assert.equal(request.proof.body,'pending copy');
        checks.push([role,step,request.index]);
        return {receivedBatch:request.proof.body,received:++received};
      }
      if (step === 'checkReturn') {
        assert.equal(role,'source');
        assert.equal(request.preview.signature,'preview only');
        assert.equal(received,1);
        checks.push([role,step]);
        return {acceptedReturn:'verified'};
      }
      if (step === 'acknowledgeActivation') {
        assert.equal(role, 'source');
        assert.equal(state.destination, 'active');
        assert.equal(request.active.body, 'peer proof');
        assert.equal(request.approval.phase, 'frozen');
        calls.push([role,step]);
        return;
      }
      if (step === 'acknowledgeReturn') {
        assert.equal(role, 'destination');
        assert.equal(state.source, 'restored');
        assert.equal(state.destination, 'released');
        calls.push([role,step]);
        return;
      }
      if (step !== 'inspect') {
        calls.push([role, step]);
        if (step === 'release') assert.equal(request.acceptedReturn, state.destination === 'active' ? 'verified' : undefined);
        assert.deepEqual(request.approval.route, route);
        assert.equal(request.approval.phase, state[role]);
        const peerKey = {offer:'ready',stage:'offer',freeze:'staged',activate:'frozen',restore:'released'}[step];
        if (peerKey) assert.equal(request[peerKey].body, 'peer proof');
        if (step === 'activate') assert.ok(request.confirmProvider && request.confirmNewAccess);
        state[role] = {offer:'offered',stage:'staged',freeze:'frozen',activate:'active',release:'released',restore:'restored',discard:'discarded'}[step];
      }
      const phase = state[role];
      const proof = {body:'peer proof',signature:'opaque',count:0};
      return {role, approval:{route:{...route},phase,attempt:phase === 'ready' ? '' : 'id1',revision:3,digest:'history'},
        targetId:phase === 'ready' ? null : 'alfred-id1', proof: phase === 'ready' ? null : proof,
        ready: role === 'destination' && ['ready','released'].includes(phase) ? proof : null};
    },
  });
  const backends = {local:machine('local','source'),server:machine('server','destination')};
  return {state,calls,checks,hosts,backends,connections,live:()=>({hosts,backend:id=>backends[id]})};
}

test('each step can be resumed from a fresh inspection without automatically activating or returning a copy', async () => {
  const {live,calls} = fixture();
  for (const step of ['offer','stage','freeze','activate','release','restore']) {
    const move = await inspectMove(live);
    assert.ok(availableSteps(move).includes(step),step);
    const count = calls.length;
    await advanceMove(live,move,step);
    assert.equal(calls.length, count + 1);
  }
  assert.deepEqual(calls, [['source','offer'],['destination','stage'],['source','freeze'],['destination','activate'],['destination','release'],['source','restore']]);
});

test('only the original computer can acknowledge the exact return before the VPS stops', async () => {
  for (const outcome of ['lost','invalid','offline','accepted']) {
    const f=fixture();
    f.state.source='frozen'; f.state.destination='active';
    const original=f.backends.local.call;
    f.backends.local.call=async(cmd,input)=>{
      const result=await original(cmd,input);
      if (input.request.step === 'checkReturn') {
        if (outcome==='lost') throw new Error('lost receipt');
        if (outcome==='invalid') return {};
        if (outcome==='offline') f.connections.server='different';
      }
      return result;
    };
    const run=advanceMove(f.live,await inspectMove(f.live),'release');
    if(outcome==='accepted') await run;
    else await assert.rejects(run,/lost|verify|changed|confirm/i);
    assert.deepEqual(f.checks,[['destination','prepareReturn',undefined],['destination','prepareReturn',0],['source','acceptPiece',0],['source','checkReturn']]);
    assert.equal(f.state.destination,outcome==='accepted'?'released':'active');
    assert.deepEqual(f.calls,outcome==='accepted'?[['destination','release']]:[]);
  }
});

test('discarding a staged copy requires no return check or activation', async () => {
  const f=fixture();
  f.state.source='offered'; f.state.destination='staged';
  await advanceMove(f.live,await inspectMove(f.live),'release');
  assert.deepEqual(f.checks,[]);
  assert.deepEqual(f.calls,[['destination','release']]);
});

test('a destination must be a full verified pairing with checked setup support before inspection', async () => {
  for (const invalid of [{tier:'chat'}, {tier:'read_only'}, {daemonHostId:undefined}, {old:true}]) {
    const f = fixture();
    Object.assign(f.hosts[0], invalid);
    if (invalid.old) f.backends.server.supports = cap => cap === 'alfred_owner_transfer_v1';
    let sent = false;
    f.backends.server.call = async () => { sent = true; };
    await assert.rejects(inspectMove(f.live), /full access|paired|update/i);
    assert.equal(sent,false);
  }
});

test('the transport rechecks the live return capability after reconnect', async () => {
  const {daemonTransport} = await import('../src/daemon/transport.ts');
  const sent = [];
  const capabilities = new Set(['alfred_owner_transfer_v1', 'alfred_paired_setup_v1', 'alfred_return_preview_v1']);
  const transport = daemonTransport({hasCapability: c => capabilities.has(c), call: cmd => sent.push(cmd)});
  const args = {expectedHostId: 'server', request: {step: 'inspect'}};
  transport.call('personal_transfer', args);
  capabilities.delete('alfred_return_preview_v1');
  assert.throws(() => transport.call('personal_transfer', args), /update/i);
  assert.throws(() => transport.call('personal_transfer', {request: args.request}), /update/i);
  assert.deepEqual(sent, ['personal_transfer']);
});

test('neither machine can start a new move with a peer too old to check a return', async () => {
  for (const role of ['local', 'server']) {
    const f = fixture();
    const original = f.backends[role].supports;
    f.backends[role].supports = cap => cap !== 'alfred_return_preview_v1' && original(cap);
    f.backends[role].call = async () => assert.fail('should require a compatible machine before dispatch');
    await assert.rejects(inspectMove(f.live), /update.*return/i);
    assert.deepEqual(f.calls, []);
  }
});

test('a changed route, capability, identity, stage or manifest cannot dispatch a move', async () => {
  const f = fixture();
  f.state.source = 'frozen';
  f.state.destination = 'staged';
  const move = await inspectMove(f.live);
  f.connections.server = 'different-host';
  await assert.rejects(advanceMove(f.live,move,'activate'));
  f.connections.server = 'vps';
  f.hosts[0].hostEndpointId = 'different-key';
  await assert.rejects(advanceMove(f.live,move,'activate'));
  f.hosts[0].hostEndpointId = 'vps-key';
  f.backends.server.supports = () => false;
  await assert.rejects(advanceMove(f.live,move,'activate'));
  f.backends.server.supports = () => true;
  move.destination.approval.digest = 'changed';
  await assert.rejects(advanceMove(f.live,move,'activate'));
  move.destination.approval.digest = 'history';
  move.destination.approval.attempt = 'previous';
  await assert.rejects(advanceMove(f.live,move,'restore'));
  assert.deepEqual(f.calls, []);
});

test('a partial copy resumes after the last verified page without re-sending earlier pages in either direction', async () => {
  for (const returning of [false,true]) {
    const f = fixture();
    f.state.source = returning ? 'frozen' : 'offered';
    f.state.destination = returning ? 'released' : 'ready';
    const sender = returning ? f.backends.server : f.backends.local;
    const receiver = returning ? f.backends.local : f.backends.server;
    const read = sender.call;
    const write = receiver.call;
    const received = [];
    const indices = [];
    let interrupt = true;
    sender.call = async (cmd, input) => {
      const status = await read(cmd, {...input,request:{step:'inspect'}});
      status.proof.count = 3;
      if (input.request.step === 'readPiece') {
        indices.push(input.request.index);
        status.proof.part = 'part-' + input.request.index;
      }
      return status;
    };
    receiver.call = async (cmd, input) => {
      const req = input.request;
      if (req.step === 'acceptPiece') {
        assert.equal(req.index, received.length);
        received.push(req.proof.part);
        if (interrupt) {
          interrupt = false;
          throw new Error('lost acknowledgement');
        }
      } else if (req.step !== 'inspect') {
        assert.equal(received.length, 3);
        return write(cmd,input);
      }
      const status = await write(cmd,{...input,request:{step:'inspect'}});
      return {...status, received:received.length, receivedBatch:received.length ? 'peer proof' : null};
    };
    const step = returning ? 'restore' : 'stage';
    await assert.rejects(advanceMove(f.live,await inspectMove(f.live),step), /lost acknowledgement/);
    assert.deepEqual(f.calls, []);
    await advanceMove(f.live,await inspectMove(f.live),step);
    assert.deepEqual(indices,[0,1,2]);
    assert.deepEqual(received,['part-0','part-1','part-2']);
    assert.equal(f.calls.length,1);
  }
});

test('a changed batch or disconnected peer stops the relay before it can commit or continue', async () => {
  for (const disconnect of [false,true]) {
    const f = fixture();
    f.state.source = 'offered';
    const move = await inspectMove(f.live);
    move.source.proof.count = 2;
    f.backends.local.call = async () => {
      if (disconnect) f.connections.server = 'new-server';
      return {proof:{...move.source.proof,body:disconnect ? 'peer proof' : 'different proof',part:'data'}};
    };
    await assert.rejects(advanceMove(f.live,move,'stage'), /changed/);
    assert.deepEqual(f.calls,[]);
  }
});

test('files have to be selected and only one explicit selection is offered', async () => {
  for (const files of [undefined,[{messageId:'m-1',line:3,name:'sample.txt',bytes:1,image:false,sha256:'hash'}]]) {
    const f = fixture();
    const move = await inspectMove(f.live);
    const send = f.backends.local.call;
    f.backends.local.call = (cmd,args) => {
      if (args.request.step === 'offer') assert.deepEqual(args.request.files, files ?? []);
      return send(cmd,args);
    };
    await advanceMove(f.live,move,'offer',files);
  }
});

test('schedule replacement requires an active verified pair, a destination grant and a fresh new command', async () => {
  const f = fixture();
  f.state.source = 'frozen';
  f.state.destination = 'active';
  const move = await inspectMove(f.live);
  const schedule = {sourceId:'s-1',version:'hash',runs:7,timezone:'UTC',dailyAt:'08:30'};
  const argv = ['echo','sample'];
  move.destination.jobs = [schedule];
  move.destination.bindings = [];
  await assert.rejects(reviewSchedule(f.live,move,schedule,argv));
  move.destination.folder = '/synthetic';
  await assert.rejects(reviewSchedule(f.live,move,schedule,[]));
  await assert.rejects(reviewSchedule(f.live,move,{...schedule,version:'changed'},argv));
  move.destination.bindings = [{attempt:'id1',sourceId:'s-1'}];
  await assert.rejects(reviewSchedule(f.live,move,schedule,argv));
  move.destination.bindings = [];
  const send = f.backends.server.call;
  const sent = [];
  f.backends.server.call = async (cmd,args) => {
    if (args.request.step === 'inspect') return send(cmd,args);
    sent.push(args.request);
  };
  await reviewSchedule(f.live,move,schedule,argv);
  assert.deepEqual(sent,[{step:'reviewSchedule',approval:move.destination.approval,folder:'/synthetic',argv,schedule,confirmReplacement:true}]);
});

function locationFixture() {
  const f = fixture();
  const inspected = [];
  for (const [id, backend] of Object.entries(f.backends)) {
    const base = backend.call;
    backend.supports = cap => ['alfred_agent_location_v1', 'alfred_return_preview_v1', 'alfred_return_receipt_v1'].includes(cap)
      || (id === 'server' && cap === 'alfred_paired_setup_v1');
    backend.call = async (cmd, args) => {
      if (args.request.step === 'locations') {
        return id === 'local' ? {hostId:'desktop', endpointId:'desktop-key', pending:[], providers:[]}
          : {hostId:'vps', endpointId:'vps-key', clientEndpointId:'paired-desktop', providers:[{id:'asst-2',name:'Provider'}], pending:[]};
      }
      if (args.request.step === 'inspectRoute') {
        inspected.push(id);
        assert.deepEqual(args.request.route, route);
        return base(cmd, {...args,request:{step:'inspect'}});
      }
      return base(cmd,args);
    };
  }
  return {...f,inspected};
}

test('location selection binds a full paired computer and moves and returns under separate reviews', async () => {
  const {moveLocations, performMove} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  assert.equal((await moveLocations(f.live)).hostId, 'desktop');
  assert.equal((await moveLocations(f.live,f.hosts[0])).providers[0].id,'asst-2');
  const move = await inspectMove(f.live,route);
  assert.equal(move.sourceName, 'This computer');
  assert.deepEqual(f.calls, []);
  const progress = [];
  const away = await performMove(f.live,move,'offer',[],step=>progress.push(step));
  assert.deepEqual(progress,['offer','stage','freeze','activate']);
  assert.deepEqual(f.calls.at(-1), ['source','acknowledgeActivation']);
  assert.deepEqual(availableSteps(away),['release']);
  const home = await performMove(f.live,away,'release',[],step=>progress.push(step));
  assert.equal(home.source.approval.phase,'restored');
  assert.deepEqual(progress.slice(-2),['release','restore']);
  assert.deepEqual(f.calls.at(-1), ['destination', 'acknowledgeReturn']);
  assert.equal(f.inspected.length,14);
});

test('a lost restore reply verifies both checkpoints and delivers the persisted receipt exactly once', async () => {
  const {performMove} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  f.state.source = 'frozen';
  f.state.destination = 'active';
  const local = f.backends.local.call, remote = f.backends.server.call;
  const receipts = [];
  f.backends.local.call = async (cmd, args) => {
    const result = await local(cmd,args);
    if (args.request.step === 'restore') throw new Error('lost restore reply');
    if (result.approval?.phase === 'restored') {
      result.approval.digest = 'new work';
      result.proof.signature = 'persisted';
    }
    return result;
  };
  f.backends.server.call = async (cmd, args) => {
    if (args.request.step === 'acknowledgeReturn') receipts.push(args.request);
    return remote(cmd,args);
  };
  const saved = await performMove(f.live,await inspectMove(f.live,route),'release',[],()=>{});
  assert.equal(saved.source.approval.phase,'restored');
  assert.deepEqual(f.calls,[['destination','release'],['source','restore'],['destination','acknowledgeReturn']]);
  assert.equal(receipts[0].restored.signature,'persisted');
  assert.equal(receipts[0].approval.attempt,'id1');
});

test('manual return checks reject a different visit and recognize cleanup that won the race', async () => {
  const {checkSavedReturn} = await import('../src/alfred/transfer.ts');
  for (const change of ['attempt','digest','revision','missing receipt','already compacted','rollback','still frozen']) {
    const f = locationFixture();
    f.state.source = 'frozen';
    f.state.destination = 'released';
    const before = await inspectMove(f.live,route);
    if (change === 'rollback') before.destination.approval.revision = 0;
    if (change !== 'still frozen') f.state.source = 'restored';
    for (const backend of Object.values(f.backends)) {
      const original = backend.call;
      backend.call = async (cmd,args) => {
        const report = await original(cmd,args);
        if (args.request.step !== 'inspectRoute') return report;
        if (change === 'attempt') {
          report.approval.attempt = 'id2';
          report.targetId = 'alfred-id2';
        }
        if (report.role === 'source') {
          if (change === 'missing receipt' || change === 'rollback') report.proof = null;
        } else {
          if (change === 'digest') report.approval.digest = 'different';
          if (change === 'revision' || change === 'already compacted') report.approval.revision++;
          if (change === 'already compacted') report.proof = null;
          if (change === 'rollback') report.approval.revision = 0;
        }
        return report;
      };
    }
    const checking = checkSavedReturn(f.live,before);
    if (['already compacted','rollback','still frozen'].includes(change)) {
      assert.equal((await checking).source.approval.phase, f.state.source);
    } else await assert.rejects(checking, /return changed|verify the restored/, change);
    assert.deepEqual(f.calls,[],change);
  }
});

test('return cleanup after another move requests only the saved receipt and rechecks the connection', async t => {
  const {watchActivationReceipts} = await import('../src/alfred/transfer.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  for (const outcome of ['saved','switched','refused']) {
    const f = locationFixture();
    const targetId = 'alfred-id1';
    const restored = {body:'saved return',signature:'signed',count:0};
    const remote = f.backends.server.call;
    const requests = [];
    for (const backend of Object.values(f.backends)) backend.host.connection.subscribe = () => () => {};
    f.backends.local.call = async (cmd, {request}) => {
      if (request.step === 'locations') return {hostId:'desktop',endpointId:'desktop-key',pending:[]};
      requests.push(request);
      if (request.step === 'inspectRoute') throw new Error('Resume the existing move for this agent first.');
      if (outcome === 'refused') throw new Error('Receipt unavailable');
      if (outcome === 'switched') f.connections.server = 'replacement';
      return restored;
    };
    f.backends.server.call = async (cmd,args) => {
      if (args.request.step !== 'locations') return requests.push(args.request);
      const locations = await remote(cmd,args);
      return {...locations,returnReceipts:[{route,targetId,revision:7,digest:'returned'}]};
    };
    const stop = watchActivationReceipts(f.live(),id=>f.backends[id].host.connection);
    await new Promise(resolve => setImmediate(resolve));
    stop();
    assert.deepEqual(requests, [
      {step:'returnReceipt',route,targetId},
      ...(outcome === 'saved' ? [{step:'acknowledgeReturn',approval:{route,phase:'released',attempt:'id1',revision:7,digest:'returned'},restored}] : []),
    ]);
  }
});

test('return cleanup with an older source inspects both machines and verifies the advertised visit', async t => {
  const {watchActivationReceipts} = await import('../src/alfred/transfer.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  for (const change of ['none','target','revision','digest','partial','invalid','missing proof']) {
    const f = locationFixture();
    f.state.source = 'restored';
    f.state.destination = 'released';
    for (const backend of Object.values(f.backends)) backend.host.connection.subscribe = () => () => {};
    const item = {route,targetId:'alfred-id1',revision:3,digest:'history'};
    if (change === 'target') item.targetId = 'alfred-old';
    if (change === 'revision') item.revision++;
    if (change === 'digest') item.digest = 'different';
    if (change === 'partial') delete item.digest;
    if (change === 'invalid') item.revision = 0;
    const source = f.backends.local, supports = source.supports, local = source.call, remote = f.backends.server.call;
    source.supports = cap => cap !== 'alfred_return_receipt_v1' && supports(cap);
    const requests = [];
    source.call = async (cmd,args) => {
      if (args.request.step !== 'locations') requests.push(args.request.step);
      if (args.request.step === 'returnReceipt') throw new Error('Unknown request');
      const result = await local(cmd,args);
      if (change === 'missing proof' && args.request.step === 'inspectRoute') result.proof = null;
      return result;
    };
    f.backends.server.call = async (cmd,args) => {
      const result = await remote(cmd,args);
      if (args.request.step === 'locations') result.returnReceipts = [item];
      return result;
    };
    const stop = watchActivationReceipts(f.live(),id=>f.backends[id].host.connection);
    await new Promise(resolve => setImmediate(resolve));
    stop();
    const invalid = ['partial','invalid'].includes(change);
    assert.deepEqual(requests, invalid ? [] : ['inspectRoute'], change);
    assert.deepEqual(f.inspected, invalid ? [] : ['local','server'], change);
    assert.deepEqual(f.calls, change === 'none' ? [['destination','acknowledgeReturn']] : [], change);
  }
});

test('return cleanup on an older destination still verifies the saved visit before acknowledging', async t => {
  const {watchActivationReceipts} = await import('../src/alfred/transfer.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  for (const targetId of ['alfred-id1','alfred-old']) {
    const f = locationFixture();
    f.state.source = 'restored';
    f.state.destination = 'released';
    for (const backend of Object.values(f.backends)) backend.host.connection.subscribe = () => () => {};
    const remote = f.backends.server.call;
    f.backends.server.call = async (cmd,args) => {
      const result = await remote(cmd,args);
      if (args.request.step === 'locations') result.returnReceipts = [{route,targetId}];
      return result;
    };
    const stop = watchActivationReceipts(f.live(),id=>f.backends[id].host.connection);
    await new Promise(resolve => setImmediate(resolve));
    stop();
    assert.deepEqual(f.inspected,['local','server']);
    assert.deepEqual(f.calls,targetId === 'alfred-id1' ? [['destination','acknowledgeReturn']] : []);
  }
});

test('return cleanup survives dialog closure, early scans and reconnect without restoring twice', async t => {
  const {watchActivationReceipts} = await import('../src/alfred/transfer.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const f = locationFixture();
  const listeners = new Set();
  for (const backend of Object.values(f.backends))
    backend.host.connection.subscribe = fn => { listeners.add(fn); return () => listeners.delete(fn); };
  const local = f.backends.local.call, remote = f.backends.server.call;
  const reply = Promise.withResolvers();
  let commit, closed = false, acknowledgements = 0;
  f.backends.local.call = async (cmd,args) => {
    if (args.request.step === 'returnReceipt') {
      if (f.state.source !== 'restored') throw new Error('Still frozen');
      return {body:'saved return',signature:'signed',count:0};
    }
    if (args.request.step !== 'restore') return local(cmd,args);
    commit = () => local(cmd,args);
    return reply.promise;
  };
  f.backends.server.call = async (cmd,args) => {
    if (args.request.step === 'acknowledgeReturn' && ++acknowledgements === 1) throw new Error('lost receipt');
    const result = await remote(cmd,args);
    if (args.request.step === 'locations' && f.state.destination === 'released' && acknowledgements < 2)
      result.returnReceipts = [{route,targetId:'alfred-id1',revision:3,digest:'history'}];
    return result;
  };
  t.after(watchActivationReceipts(f.live(),id=>f.backends[id].host.connection));
  await flush();
  f.state.source = 'frozen';
  f.state.destination = 'released';
  const dialog = () => { if (closed) throw new Error('closed'); return f.live(); };
  const failed = assert.rejects(advanceMove(dialog,await inspectMove(dialog,route),'restore'),/closed|lost/);
  await flush();
  closed = true;
  t.mock.timers.tick(60_000);
  await flush();
  assert.equal(acknowledgements,0);
  await commit();
  reply.reject(new Error('lost reply'));
  await failed;
  t.mock.timers.tick(60_000);
  await flush();
  assert.equal(acknowledgements,1);
  for (const host of [undefined,'vps']) {
    f.connections.server = host;
    listeners.forEach(fn=>fn());
    await flush();
  }
  assert.deepEqual(f.calls,[['source','restore'],['destination','acknowledgeReturn']]);
});

test('a lost return receipt leaves the restored agent usable and can be retried on an explicit move',async()=>{
  const f = locationFixture();
  f.state.source = 'frozen';
  f.state.destination = 'released';
  const original = f.backends.server.call;
  let attempts = 0;
  f.backends.server.call = async (cmd,args)=>{
    if (args.request.step !== 'acknowledgeReturn') return original(cmd,args);
    assert.equal(args.request.restored.body, 'peer proof');
    assert.equal(args.request.approval.phase, 'released');
    assert.equal(f.state.source, 'restored');
    if (++attempts === 1) throw new Error('ack lost');
  };
  await advanceMove(f.live,await inspectMove(f.live,route),'restore');
  assert.equal(f.state.source,'restored');
  const next = await inspectMove(f.live,route);
  assert.equal(attempts,1);
  assert.deepEqual(availableSteps(next),['offer']);
  await advanceMove(f.live,next,'offer');
  assert.equal(attempts,2);
  assert.equal(f.state.source,'offered');
});

test('a new offer tolerates a concurrent receipt only for the same compacted release', async () => {
  for (const changed of [true,false]) {
    const f = locationFixture();
    f.state.source = 'restored';
    f.state.destination = 'released';
    const previous = await inspectMove(f.live,route);
    const remote = f.backends.server.call;
    f.backends.server.call = async (cmd,args) => {
      if (args.request.step === 'acknowledgeReturn') throw new Error('already acknowledged');
      const report = await remote(cmd,args);
      if (args.request.step === 'inspectRoute') {
        report.proof = null;
        report.approval.revision++;
        if (changed) report.approval.digest = 'unrelated';
      }
      return report;
    };
    const start = advanceMove(f.live,previous,'offer');
    if (changed) await assert.rejects(start,/already acknowledged/);
    else assert.equal((await start).source.approval.phase,'offered');
    assert.deepEqual(f.calls,changed ? [] : [['source','offer']]);
  }
});

test('location review stops at a dropped activation and only a fresh decision resumes it',async()=>{
  const {performMove} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  await assert.rejects(performMove(f.live, await inspectMove(f.live,route),'offer',[],step=>{
    if(step==='activate') f.hosts[0].tier = 'chat';
  }),/full access/);
  assert.deepEqual(f.state,{source:'frozen',destination:'staged'});
  f.hosts[0].tier='full';
  const pending = await inspectMove(f.live,route);
  assert.deepEqual(availableSteps(pending),['activate','release']);
  assert.equal(f.calls.length,3);
  await performMove(f.live,pending,'activate',[],()=>{});
  assert.equal(f.state.destination,'active');
});

test('location checks refuse a replaced endpoint, wrong route, offline or ambiguous target', async () => {
  const {destinationProblem, moveLocations} = await import('../src/alfred/transfer.ts');
  const f=locationFixture();
  const entry=f.hosts[0];
  assert.match(destinationProblem(f.live(),{...entry,transport:undefined}),/pair/i);
  assert.match(destinationProblem(f.live(),{...entry,tier:'chat'}),/full/i);
  f.hosts.push({...entry,id:'second'});
  assert.match(destinationProblem(f.live(),entry),/duplicate/i);
  f.hosts.pop();
  const base = f.backends.server.call;
  f.backends.server.call = async (...args)=>{
    const pending=base(...args);
    f.hosts[0]={...entry,hostEndpointId:'new-key'};
    return pending;
  };
  await assert.rejects(moveLocations(f.live,entry),/changed/);
  assert.equal(f.calls.length,0);
  f.hosts[0]=entry;
  f.backends.server.call = base;
  f.backends.local.call = async ()=>({role:'source',approval:{route:{...route,sourceAssistantId:'other'}}});
  await assert.rejects(inspectMove(f.live,route),/changed/);
  assert.equal(f.calls.length,0);
  f.backends.server.host.connection.get = ()=>({status:{kind:'offline'}});
  assert.equal(destinationProblem(f.live(),entry),'Offline');
});

test('closing a location review after staging leaves the original writable until reviewed again', async () => {
  const {performMove} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  let closed = false;
  const live = () => {
    if (closed) throw new Error('Move closed');
    return f.live();
  };
  await assert.rejects(performMove(live, await inspectMove(live, route), 'offer', [], step => {
    if (step === 'freeze') closed = true;
  }), /closed/);
  assert.deepEqual(f.state, {source:'offered',destination:'staged'});
  assert.deepEqual(availableSteps(await inspectMove(f.live, route)), ['freeze','release']);
  assert.deepEqual(f.calls, [['source','offer'],['destination','stage']]);
});

test('a different move attempt during an automatic sequence stops before staging', async () => {
  const {performMove} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  const initial = await inspectMove(f.live, route);
  const call = f.backends.local.call;
  f.backends.local.call = async (cmd, args) => {
    const report = await call(cmd, args);
    if (args.request.step === 'inspectRoute') report.approval.attempt = 'another';
    return report;
  };
  await assert.rejects(performMove(f.live, initial, 'offer', [], () => {}), /Another move/);
  assert.deepEqual(f.calls, [['source','offer']]);
});

test('losing a pairing allows local cancellation only for the exact outstanding writable offer', async () => {
  const {cancellableOffer, cancelOffer} = await import('../src/alfred/transfer.ts');
  const f = locationFixture();
  f.hosts.length = 0;
  const pending = {route, canCancel:true, targetId:'first'};
  const writes = [];
  f.backends.local.call = async (cmd, {request}) => {
    assert.equal(cmd,'personal_transfer');
    if (request.step === 'locations') return {hostId:'desktop',endpointId:'desktop-key',pending:[pending]};
    writes.push(request);
    return {approval:{route,phase:'discarded'}};
  };
  const id = await cancellableOffer(f.live,route);
  assert.equal(id,'first');
  pending.canCancel=false;
  await assert.rejects(cancelOffer(f.live,route,id), /changed/);
  pending.canCancel=true;
  pending.targetId='second';
  await assert.rejects(cancelOffer(f.live,route,id), /changed/);
  await assert.rejects(cancelOffer(f.live,{...route,sourceAssistantId:'another'},'second'), /changed/);
  assert.deepEqual(writes,[]);
  await cancelOffer(f.live,route,'second');
  assert.deepEqual(writes,[{step:'cancelOffer',route,targetId:'second'}]);
});

test('an imported agent switches from its current PC to a VPS or this desktop without contacting the first host', async () => {
  const { performMove } = await import('../src/alfred/transfer.ts');
  for (const controller of ['paired', 'destination']) {
    const current = { id:'pc', remote:true, name:'Studio PC', transport:'paired', tier:'full',
      hostEndpointId:'pc-key', daemonHostId:'pc-owner' };
    const target = controller === 'paired' ? { id:'server', remote:true, name:'Linux VPS', transport:'paired',
      tier:'full', hostEndpointId:'vps-key', daemonHostId:'vps' }
      : { id:'local', remote:false, name:'This computer', hostEndpointId:'desk-key', daemonHostId:'desk' };
    const selected = { ...route, controller, sourceHostId:current.daemonHostId, sourceEndpointId:current.hostEndpointId,
      sourceAssistantId:'alfred-previous', destinationHostId:target.daemonHostId, destinationEndpointId:target.hostEndpointId };
    const state = {...phases};
    const calls = [];
    const machine = (host,role) => ({
      supports:()=>true,
      host:{connection:{get:()=>({status:{kind:'connected',hostId:host.daemonHostId}})}},
      async call(cmd,{request,expectedHostId}) {
        assert.equal(cmd,'personal_transfer');
        assert.equal(expectedHostId, host.remote ? host.daemonHostId : undefined);
        assert.deepEqual(request.route ?? request.approval.route,selected);
        if (request.step !== 'inspectRoute') {
          calls.push([host.id,request.step]);
          if (request.step === 'acknowledgeActivation') {
            assert.equal(request.active.body, 'signed');
            if (!request.active.signature) throw new Error('lost activation receipt');
            return;
          }
          if (request.step === 'activationReceipt') {
            assert.equal(request.approval.phase, 'frozen');
            return {body:'signed',signature:'reissued',count:0};
          }
          state[role]={offer:'offered',stage:'staged',freeze:'frozen',activate:'active'}[request.step];
        }
        const phase=state[role];
        return {role,approval:{route:selected,phase,attempt:phase==='ready'?'':'attempt',digest:'match'},
          targetId:phase==='ready'?null:'alfred-attempt',proof:{count:0,body:'signed'},ready:{count:0,body:'ready'}};
      }
    });
    const backends = {pc:machine(current,'source'),[target.id]:machine(target,'destination')};
    const live = () => ({hosts:[current,target],backend:id=>{
      assert.ok(backends[id], 'only contact the active pair');
      return backends[id];
    }});
    const first = await inspectMove(live, selected);
    assert.equal(first.sourceName, current.name);
    assert.equal(first.destinationName, target.name);
    assert.deepEqual(calls,[]);
    current.hostEndpointId='replaced';
    await assert.rejects(advanceMove(live, first, 'offer'));
    current.hostEndpointId='pc-key';
    assert.deepEqual(calls,[]);
    const moved = await performMove(live,first,'offer',[],()=>{});
    assert.deepEqual(calls, [['pc','offer'],[target.id,'stage'],['pc','freeze'],[target.id,'activate'],['pc','acknowledgeActivation'],
      [target.id,'activationReceipt'],['pc','acknowledgeActivation']]);
    assert.deepEqual(availableSteps(moved),['release']);
  }
});

test('activation only reports the exact frozen and active pair, with or without a reply', async () => {
  for (const lost of [true, false]) {
    for (const change of ['none', 'staged', 'source phase', 'digest', 'target', 'attempt', 'route', 'replacement']) {
      const f = locationFixture();
      f.state.source = 'frozen';
      f.state.destination = 'staged';
      const before = await inspectMove(f.live, route);
      const local = f.backends.local.call, remote = f.backends.server.call;
      f.backends.local.call = async (cmd,args) => {
        const result = await local(cmd,args);
        if (args.request.step !== 'inspectRoute') return result;
        if (change === 'digest') result.approval.digest = 'other';
        if (change === 'source phase') result.approval.phase = 'restored';
        return result;
      };
      f.backends.server.call = async (cmd,args) => {
        const result = await remote(cmd,args);
        if (args.request.step === 'activate') {
          if (change === 'replacement') f.backends.server = { ...f.backends.server };
          if (lost) throw new Error('reply lost');
          return result;
        }
        if (change === 'staged') result.approval.phase = 'staged';
        if (change === 'target') result.targetId = 'alfred-other';
        if (change === 'attempt') result.approval.attempt = 'other';
        if (change === 'route') result.approval.route.clientEndpointId = 'other';
        return result;
      };
      const result = advanceMove(f.live,before,'activate');
      if (change === 'none') assert.equal((await result).destination.approval.phase, 'active');
      else await assert.rejects(result, /lost|changed|disagree|verify/i, change);
      assert.deepEqual(f.calls.filter(([,step]) => step !== 'acknowledgeActivation'), [['destination','activate']], change);
    }
  }
});

test('reconnecting after a committed activation recovers only the signed cleanup for that attempt', async () => {
  const { watchActivationReceipts } = await import('../src/alfred/transfer.ts');
  for (const lost of ['activate', 'acknowledgeActivation']) {
    const f = locationFixture();
    f.state.source = 'frozen';
    f.state.destination = 'staged';
    const listeners = new Set();
    for (const backend of Object.values(f.backends)) {
      backend.host.connection.subscribe = fn => { listeners.add(fn); return () => listeners.delete(fn); };
    }
    const refresh = async () => {
      listeners.forEach(fn => fn());
      await new Promise(resolve => setImmediate(resolve));
    };
    const local = f.backends.local.call, remote = f.backends.server.call;
    let interrupted = false, folded = false;
    const disconnect = () => {
      interrupted = true;
      f.connections.server = undefined;
      listeners.forEach(fn => fn());
      throw new Error('reply lost');
    };
    f.backends.local.call = async (cmd,args) => {
      const {request} = args;
      if (request.step === 'locations') return {...await local(cmd,args),
        pending:[{route,targetId:'alfred-id1',needsReceipt:!folded}]};
      if (request.step === 'acknowledgeActivation') {
        if (!interrupted && lost === request.step) disconnect();
        assert.equal(request.active.signature,'reissued');
        folded = true;
      }
      return local(cmd,args);
    };
    const receipts = [];
    f.backends.server.call = async (cmd,args) => {
      const {request} = args;
      if (request.step === 'activationReceipt') {
        if (f.state.destination !== 'active') throw new Error('still staged');
        receipts.push([request.approval.attempt,args.expectedHostId]);
        return {body:'peer proof',signature:'reissued',count:0};
      }
      const result = await remote(cmd,args);
      if (lost === 'activate' && request.step === lost) disconnect();
      return result;
    };
    const stop = watchActivationReceipts(f.live(), id => f.backends[id].host.connection);
    await refresh();
    const before = await inspectMove(f.live,route);
    await assert.rejects(advanceMove(f.live,before,'activate'), /reply lost|changed|reconnect/i);
    assert.deepEqual(f.state,{source:'frozen',destination:'active'});
    assert.equal(folded,false);
    f.connections.server = 'vps';
    await refresh();
    assert.deepEqual(f.calls,[['destination','activate'],['source','acknowledgeActivation']]);
    assert.ok(folded);
    await refresh();
    assert.deepEqual(receipts,[['id1','vps']]);
    stop();
    assert.equal(listeners.size,0);
  }
});

test('startup cleanup skips stale attempts, replaced pairings and already folded copies', async () => {
  const { watchActivationReceipts } = await import('../src/alfred/transfer.ts');
  for (const changed of ['attempt', 'pairing', 'folded', 'closed', 'none']) {
    const f = locationFixture();
    f.state.source = 'frozen';
    f.state.destination = 'active';
    const local = f.backends.local.call, remote = f.backends.server.call;
    let requests = 0;
    f.backends.local.call = async (cmd,args) => {
      const result = await local(cmd,args);
      if (args.request.step === 'locations') result.pending = [{
        route, targetId:changed === 'attempt' ? 'alfred-old' : 'alfred-id1', needsReceipt:changed !== 'folded'
      }];
      return result;
    };
    f.backends.server.call = async (cmd,args) => {
      if (args.request.step !== 'activationReceipt') return remote(cmd,args);
      requests++;
      if (changed === 'pairing') f.hosts[0].hostEndpointId = 'replaced';
      if (changed === 'closed') stop();
      return {body:'peer proof',signature:'reissued',count:0};
    };
    const stop = watchActivationReceipts(f.live(), id => ({
      get:f.backends[id].host.connection.get, subscribe:() => () => {}
    }));
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(requests, ['attempt','folded'].includes(changed) ? 0 : 1, changed);
    assert.deepEqual(f.calls, changed === 'none' ? [['source','acknowledgeActivation']] : [], changed);
    stop();
  }
});

for (const race of ['early reconnect', 'dialog closed', 'dialog closed with reply missing']) {
  test(`cleanup survives ${race} while activation is still pending`, async t => {
    const { watchActivationReceipts } = await import('../src/alfred/transfer.ts');
    t.mock.timers.enable({apis:['setTimeout']});
    const flush = () => new Promise(resolve => setImmediate(resolve));
    const tick = async () => { t.mock.timers.tick(60_000); await flush(); };
    const f = locationFixture();
    const listeners = new Set();
    for (const backend of Object.values(f.backends)) {
      backend.host.connection.subscribe = fn => { listeners.add(fn); return () => listeners.delete(fn); };
    }
    const local = f.backends.local.call, remote = f.backends.server.call;
    let open = true, folded = false, scans = 0;
    const receipts = [];
    const reply = Promise.withResolvers();
    let commit;
    f.backends.local.call = async (cmd, args) => {
      const result = await local(cmd,args);
      if (args.request.step === 'locations') {
        scans++;
        if (f.state.source === 'frozen' && !folded)
          result.pending = [{route,targetId:'alfred-id1',needsReceipt:true}];
      }
      if (args.request.step === 'acknowledgeActivation') {
        assert.equal(args.request.active.signature,'reissued');
        folded = true;
      }
      return result;
    };
    f.backends.server.call = async (cmd, args) => {
      const {request} = args;
      if (request.step === 'activate') {
        commit = () => remote(cmd,args);
        return reply.promise;
      }
      if (request.step === 'activationReceipt') {
        receipts.push([request.approval.attempt,args.expectedHostId]);
        if (f.state.destination !== 'active') throw new Error('still staged');
        return {body:'peer proof',signature:'reissued',count:0};
      }
      return remote(cmd,args);
    };
    const stop = watchActivationReceipts(f.live(), id => f.backends[id].host.connection);
    t.after(stop);
    await flush(); // No move existed at startup.
    f.state.source = 'frozen';
    f.state.destination = 'staged';
    const before = await inspectMove(f.live,route);
    const dialog = () => { if (!open) throw new Error('Move closed.'); return f.live(); };
    const failed = assert.rejects(advanceMove(dialog,before,'activate'), /closed|reply lost/i);
    if (race === 'early reconnect') {
      f.connections.server = undefined;
      listeners.forEach(fn => fn());
      reply.reject(new Error('reply lost'));
      await failed;
      f.connections.server = 'vps';
      listeners.forEach(fn => fn());
      await flush();
      assert.equal(receipts.length,1);
    } else {
      open = false;
    }
    await tick();
    assert.deepEqual(f.calls,[]);
    const active = await commit();
    if (race === 'dialog closed') {
      reply.resolve(active);
      await failed;
    }
    await tick();
    assert.ok(folded, 'the old host received the signed receipt without another reconnect');
    assert.deepEqual(f.calls,[['destination','activate'],['source','acknowledgeActivation']]);
    assert.deepEqual(receipts.at(-1),['id1','vps']);
    if (race === 'dialog closed with reply missing') {
      reply.reject(new Error('reply lost'));
      await failed;
    }
    await tick();
    const settled = scans;
    await tick();
    assert.equal(scans,settled);
    assert.equal(f.calls.length,2);
  });
}

test('receipt retries back off and discard a late proof after a connection change', async t => {
  const { watchActivationReceipts } = await import('../src/alfred/transfer.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  const advance = async ms => {
    t.mock.timers.tick(ms);
    await new Promise(resolve => setImmediate(resolve));
  };
  const f = locationFixture();
  f.state.source = 'frozen';
  f.state.destination = 'active';
  const local = f.backends.local.call, remote = f.backends.server.call;
  const pending = Promise.withResolvers();
  let scans = 0, requests = 0;
  f.backends.local.call = async (cmd,args) => {
    if (args.request.step !== 'locations') return local(cmd,args);
    if (++scans === 1) throw new Error('lost checkpoint response');
    return {...await local(cmd,args),pending:[{route,targetId:'alfred-id1',needsReceipt:true}]};
  };
  f.backends.server.call = async (cmd,args) => {
    if (args.request.step !== 'activationReceipt') return remote(cmd,args);
    if (++requests === 1) throw new Error('receipt unavailable');
    return pending.promise;
  };
  const listeners = new Set();
  const stop = watchActivationReceipts(f.live(), id => ({
    get:f.backends[id].host.connection.get,
    subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); }
  }));
  t.after(stop);
  await advance(0);
  await advance(1000);
  assert.equal(requests,1);
  await advance(1000);
  assert.equal(requests,1);
  await advance(1000);
  assert.equal(requests,2);
  await advance(60_000);
  assert.equal(scans,3, 'a slow receipt must not trigger overlapping scans');
  f.connections.server = undefined;
  listeners.forEach(fn => fn());
  f.hosts[0].hostEndpointId = 'replacement';
  f.connections.server = 'vps';
  listeners.forEach(fn => fn());
  pending.resolve({body:'peer proof',signature:'reissued',count:0});
  await advance(0);
  await advance(60_000);
  assert.equal(requests,2);
  assert.deepEqual(f.calls,[]);
  stop();
  const stopped = scans;
  await advance(60_000);
  assert.equal(scans,stopped);
});
