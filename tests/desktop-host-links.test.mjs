import test from 'node:test';
import assert from 'node:assert/strict';
const mod = await import('../desktop/hostLinks.mjs').catch(()=>({}));
test('replacing one host link preserves other hosts and windows and drops stale traffic',async()=>{
  assert.equal(typeof mod.createHostLinks,'function');
  const links=[];const events=[];
  const pool=mod.createHostLinks({open:async(hostId,handlers)=>{
    const link={hostId,handlers,sent:[],closed:false,send(line){this.sent.push(line);},close(){this.closed=true;handlers.onClose('closed');}};
    links.push(link);return link;
  },emit:(...args)=>events.push(args)});
  const m=await pool.connect(1,'local');const r=await pool.connect(1,'at');
  await pool.connect(2,'at');await pool.connect(1,'at');
  pool.send(1,'at',r,'stale');pool.send(1,'local',m,'mac');
  assert.deepEqual(links[0].sent,['mac']);assert.deepEqual(links[1].sent,[]);
  assert.equal(links[0].closed,false);assert.equal(links[1].closed,true);assert.equal(links[2].closed,false);
  links[1].handlers.onLine('stale-event');assert.equal(events.some(e=>e.includes('stale-event')),false);
  pool.destroy(1);assert.equal(links[2].closed,false);
});
test('late opening a link after destruction closes it without publishing events',async()=>{
  assert.equal(typeof mod.createHostLinks,'function');
  let finish;let closed=false;
  const pool=mod.createHostLinks({open:()=>new Promise(r=>finish=r),emit:()=>assert.fail('late event')});
  const opening=pool.connect(1,'at');pool.destroy(1);finish({close(){closed=true;}});
  await assert.rejects(opening,/replaced|closed/i);assert.equal(closed,true);
});

test('only a matching current paired welcome admits a checked Alfred message', async () => {
  const {verifiedLink, checkWelcome} = await import('../desktop/hostIdentity.mjs');
  const paired = {id:'vps',transport:'paired',hostEndpointId:'endpoint',daemonHostId:'owner'};
  let saved = paired;
  const sent = [];
  let receive;
  const pool = mod.createHostLinks({
    emit:()=>{},
    open:(_id,handlers) => verifiedLink({
      remote:saved, handlers,
      accept:welcome=>checkWelcome(paired.daemonHostId,welcome),
      open:async callbacks => {
        receive = callbacks.onLine;
        return {send:line => sent.push(JSON.parse(line)),close(){}};
      },
    }),
  });
  const frame = {id:4,cmd:'personal_send_checked',args:{expectedHostId:'owner',assistantId:'a',requestId:'one',text:'One',afterEvent:2}};
  const send = (gen,message=frame,current=saved) => pool.sendPairedAlfred(1,'vps',gen,message,current);
  const greet = (gen,capabilities=['alfred_delivery_v1']) => {
    pool.send(1,'vps',gen,JSON.stringify({id:1,cmd:'hello',args:{protocol:1}}));
    receive(JSON.stringify({id:1,ok:{protocol:1,host_id:'owner',capabilities}}));
  };
  const first = await pool.connect(1,'vps');
  assert.equal(send(first),false);
  greet(first);
  assert.equal(send(first,frame,null),false);
  assert.equal(send(first,frame,{...paired,hostEndpointId:'replacement'}),false);
  assert.equal(send(first,frame,{...paired,daemonHostId:'other'}),false);
  assert.equal(send(first,{...frame,args:{...frame.args,expectedHostId:'other'}}),false);
  assert.equal(send(first,{...frame,cmd:'personal_send'}),false);
  assert.equal(send(first,{...frame,cmd:'personal_decide'}),false);
  assert.equal(send(first),true);
  const second = await pool.connect(1,'vps');
  greet(second,[]);
  assert.equal(send(first),false);
  assert.equal(send(second),false);
  saved = {...paired,transport:'ssh'};
  const ssh = await pool.connect(1,'vps');
  greet(ssh);
  assert.equal(send(ssh),false);
  assert.equal(send(ssh,frame,paired),false);
  pool.removeHost('vps');
  assert.equal(send(ssh,frame,paired),false);
  assert.deepEqual(sent.filter(message => message.cmd !== 'hello'),[frame]);
});

test('the desktop and daemon client carry paired link changes as retryable and SSH refusal as final',async t=>{
  const {DaemonClient} = await import('../src/daemon/client.ts');
  const {verifiedLink,checkWelcome} = await import('../desktop/hostIdentity.mjs');
  const host = {id:'qa',transport:'paired',hostEndpointId:'endpoint',daemonHostId:'owner'};
  const request = {assistantId:'a',expectedHostId:'owner',requestId:'unique',afterEvent:0,text:'test'};
  let current = host, received = 0, line;
  const pool = mod.createHostLinks({
    emit:(windowId,id,gen,channel,value)=>{
      assert.equal(windowId,1);
      assert.equal(id,'qa');
      assert.equal(channel,'daemon:line');
      queueMicrotask(()=>line(value));
    },
    open:(_id,handlers)=>verifiedLink({
      handlers,remote:host,accept:w=>checkWelcome(host.daemonHostId,w),
      open:async callbacks=>({
        send(data){
          const frame=JSON.parse(data);
          if(frame.cmd==='hello') callbacks.onLine(JSON.stringify({id:frame.id,ok:{
            protocol:1,host_id:'owner',max_frame_bytes:100000,boot_id:'b',last_seq:0,resumed:false,capabilities:['alfred_delivery_v1']
          }}));
          else {
            assert.equal(frame.cmd,'personal_send_checked');
            assert.deepEqual(frame.args,request);
            received++;
            callbacks.onLine(JSON.stringify({id:frame.id,ok:{eventId:'pe-1'}}));
          }
        }, close(){}
      }),
    })
  });
  const gen = await pool.connect(1,'qa');
  const client = new DaemonClient(async()=>({
    send(data){
      const frame=JSON.parse(data);
      if(frame.cmd==='hello')pool.send(1,'qa',gen,data);
      else pool.sendPairedAlfred(1,'qa',gen,frame,current);
    },
    onLine:cb=>{line=cb},onClose:()=>{},close:()=>pool.destroy(1),
  }));
  t.after(()=>client.close());
  await client.start();
  const send=()=>client.call('personal_send_checked',request);
  assert.deepEqual(await send(),{eventId:'pe-1'});
  current={...host,hostEndpointId:'replacement'};
  await assert.rejects(send(),{reason:'alfred_link_changed'});
  current={...host,transport:'ssh'};
  await assert.rejects(send(),e=>e.reason===undefined && e.message.includes('SSH'));
  current=host;
  await pool.connect(1,'qa');
  await assert.rejects(send(),{reason:'alfred_link_changed'});
  assert.equal(received,1);
});

test('task responses, moves and setup require the live full pairing, verified host and matching generation', async () => {
  const { needsAttestation } = await import('../desktop/provenance.mjs');
  const { verifiedLink, checkWelcome, usesPairedAlfred } = await import('../desktop/hostIdentity.mjs');
  const remote = { id: 'home', transport: 'paired', tier: 'full', hostEndpointId: 'peer-1', daemonHostId: 'host' };
  const welcome = { protocol: 1, host_id: 'host', capabilities: ['alfred_task_controls_v1','alfred_reply_stop_v1','alfred_chat_work_v1','alfred_owner_transfer_v1','alfred_return_preview_v1','assistant_workspace_v4','alfred_paired_setup_v1','alfred_worker_threads_v1','assistant_task_lifecycle_v1','assistant_conversation_handoff_v1'], access: { tier: 'full' } };
  const create = { id: 6, cmd: 'personal_create', args: { expectedHostId: 'host', workspaceVersion: 4, name: 'Alfred' } };
  const inspect = { id: 7, cmd: 'personal_transfer', args: { expectedHostId: 'host', request: { step: 'inspect' } } };
  const stage = (extra = {}) => ({ ...inspect, id: 8, args: { ...inspect.args, request: { step: 'stage', approval: {
    route: { destinationHostId: 'host', destinationEndpointId: 'peer-1', ...extra }
  } } } });
  const common = { expectedHostId:'host', assistantId:'a', expectedRevision:3 };
  const stopWork = { id:9, cmd:'personal_handoff_control', args:{...common, action:'stop', requestId:'r', taskId:'t', expectedTaskRevision:4} };
  const removeWork = { id:10, cmd:'personal_task_lifecycle', args:{...common, action:'delete', task:{source:'delegated', taskId:'t', revision:4}} };
  const restoreWork = { ...removeWork, id:11, args:{...removeWork.args, action:'restore'} };
  const workActions = [stopWork, removeWork, restoreWork];
  const setup = [create, inspect, stage()];
  for (const {cmd} of [...setup, ...workActions]) {
    assert.ok(usesPairedAlfred(cmd), cmd);
    assert.ok(needsAttestation(cmd, false), cmd);
  }
  const chat = { id: 5, cmd: 'personal_chat_reply_checked', args: { expectedHostId: 'host', text: 'what needs approval?', target: { kind: 'review' } } };
  const answer = { id: 2, cmd: 'personal_decide_checked', args: { expectedHostId: 'host', approve: true } };
  const cancel = { id: 3, cmd: 'personal_cancel_checked', args: { expectedHostId: 'host', taskId: 'pt-1' } };
  const stop = { id: 4, cmd:'personal_reply_cancel', args:{ assistantId:'a', eventId:'pe-2', requestId:'stop', expectedHostId:'host', expectedRequestId:'voice:turn' } };
  let handshake, route;
  const sent = [], events = [];
  const pool = mod.createHostLinks({
    open: (_, handlers) => verifiedLink({
      remote: route, handlers, accept: ok => checkWelcome(remote.daemonHostId, ok),
      open: async callbacks => {
        handshake = ok => callbacks.onLine(JSON.stringify({ id: 1, ok }));
        return { send: line => { const frame = JSON.parse(line); if (frame.cmd !== 'hello') sent.push(frame); }, close() {} };
      },
    }),
    emit: (...event) => events.push(event),
  });
  const trySend = (gen, frame = answer, current = remote) => pool.sendPairedAlfred(1, 'home', gen, frame, current);
  const connect = async (selected = remote) => {
    route = selected;
    const gen = await pool.connect(1, 'home');
    pool.send(1, 'home', gen, JSON.stringify({ id: 1, cmd: 'hello' }));
    assert.equal(trySend(gen), false);
    return gen;
  };
  for (const unsupported of [{ access: null }, { access: { tier: 'read_only' } }, { capabilities: [] }, { host_id: 'other' }]) {
    const gen = await connect();
    handshake({ ...welcome, ...unsupported });
    assert.equal(trySend(gen), false);
    assert.equal(trySend(gen,stop), false);
    assert.equal(trySend(gen,chat), false);
    for (const frame of [...setup, ...workActions]) assert.equal(trySend(gen,frame), false);
  }
  for (const [missing, frames] of [['alfred_worker_threads_v1',workActions], ['assistant_task_lifecycle_v1',[removeWork,restoreWork]], ['assistant_conversation_handoff_v1',[stopWork]], ['alfred_paired_setup_v1', setup], ['assistant_workspace_v4', [create]], ['alfred_owner_transfer_v1', [inspect, stage()]], ['alfred_return_preview_v1', [inspect, stage()]]]) {
    const gen = await connect();
    handshake({ ...welcome, capabilities: welcome.capabilities.filter(name => name !== missing) });
    for (const frame of frames) assert.equal(trySend(gen, frame), false);
  }
  for (const invalid of [{ transport: 'ssh' }, { hostEndpointId: '' }, { daemonHostId: null }]) {
    const gen = await connect({ ...remote, ...invalid });
    handshake(welcome);
    assert.equal(trySend(gen), false);
  }
  const old = await connect();
  handshake(welcome);
  const replaced = await connect();
  handshake(welcome);
  assert.equal(trySend(old), false);
  pool.removeHost('home');
  const gen = await connect();
  handshake(welcome);
  assert.equal(trySend(old), false);
  assert.equal(trySend(replaced), false);
  assert.equal(trySend(gen, { ...answer, args: { expectedHostId: 'other' } }), false);
  assert.equal(trySend(gen, { ...stop, args:{...stop.args,expectedRequestId:undefined} }), false);
  for (const cmd of ['personal_decide', 'personal_cancel', 'personal_decide_always', 'personal_send_checked', 'room_post']) {
    assert.equal(trySend(gen, { ...answer, cmd }), false);
  }
  for (const changed of [{ id: 'different' }, { tier: 'chat' }, { hostEndpointId: 'other' }, { daemonHostId: 'other' }, { transport: 'ssh' }]) {
    assert.equal(trySend(gen, cancel, { ...remote, ...changed }), false);
    assert.equal(trySend(gen, stop, { ...remote, ...changed }), false);
    assert.equal(trySend(gen, chat, { ...remote, ...changed }), false);
    for (const frame of [...setup,...workActions]) assert.equal(trySend(gen, frame, { ...remote, ...changed }), false);
  }
  for (const extra of [{ action:'retry' }, { action:'continue' }, { confirmation:{} }, { requestId:'' }, { expectedTaskRevision:-1 }]) {
    assert.equal(trySend(gen, {...stopWork, args:{...stopWork.args,...extra}}),false);
  }
  for (const extra of [{ action:'empty' }, { tasks:[removeWork.args.task] }, { expectedDeleted:['t'] },
    { task:{...removeWork.args.task,source:'personal'} }, { task:{...removeWork.args.task,revision:undefined} }]) {
    assert.equal(trySend(gen, {...removeWork, args:{...removeWork.args,...extra}}),false);
  }
  for (const frame of [...setup, ...workActions]) {
    if (workActions.includes(frame)) for (const extra of [{expectedRevision:undefined},{assistantId:' '}])
      assert.equal(trySend(gen,{...frame,args:{...frame.args,...extra}}),false);
    assert.equal(trySend(old, frame), false);
    assert.equal(trySend(gen, { ...frame, args: { ...frame.args, expectedHostId: 'another' } }), false);
  }
  assert.equal(trySend(gen, { ...create, args: { expectedHostId: 'host' } }), false);
  assert.equal(trySend(gen, stage({ destinationHostId: 'another' })), false);
  assert.equal(trySend(gen, stage({ destinationEndpointId: 'other' })), false);
  assert.equal(trySend(gen, { ...inspect, args: { ...inspect.args, request: { step: 'release' } } }), false);
  assert.ok(events.some(event => String(event.at(-1)).includes('full access')));
  assert.deepEqual(sent, []);
  assert.equal(trySend(gen, { ...answer, extra: 'ignored' }), true);
  assert.equal(trySend(gen, cancel), true);
  assert.equal(trySend(gen, stop), true);
  assert.equal(trySend(gen, chat), true);
  for (const frame of [...setup,...workActions]) assert.equal(trySend(gen, frame), true);
  pool.close(1, 'home', gen);
  assert.equal(trySend(gen, cancel), false);
  assert.deepEqual(sent, [answer, cancel, stop, chat, ...setup, ...workActions]);
});

test('the installed move checks both live generations, desktop identity and target before and after issuing a receipt',async()=>{
  const {verifiedLink,checkWelcome}=await import('../desktop/hostIdentity.mjs');
  const entry={id:'desk',daemonHostId:'computer',hostEndpointId:'pin',transport:'paired',tier:'full'};
  const route={sourceHostId:'this-machine',destinationHostId:'computer',destinationEndpointId:'pin',clientEndpointId:'controller'};
  const request={step:'inspectRoute',route};
  const writes=[];
  const pool=mod.createHostLinks({
    open:(id,handlers)=>verifiedLink({
      remote:id==='local'?null:entry,handlers,accept:welcome=>checkWelcome(undefined,welcome),
      open:async callbacks=>({send(line){
        const frame=JSON.parse(line);
        if(frame.cmd!=='hello') {writes.push(frame);return;}
        callbacks.onLine(JSON.stringify({id:1,ok:{host_id:id==='local'?'this-machine':'computer',protocol:1,
          capabilities:['alfred_return_preview_v1','alfred_paired_setup_v1','alfred_agent_location_v1'],access:{tier:'full'}}}));
      },close(){}}),
    }),emit(){},
  });
  async function connect(id) {
    const gen=await pool.connect(1,id);
    pool.send(1,id,gen,JSON.stringify({id:1,cmd:'hello'}));
    return gen;
  }
  const local=await connect('local');
  let current=entry;
  const bind=(client='controller')=>pool.bindAgentMove(1,'local',local,request,()=>[current],()=>client);
  assert.throws(()=>bind(),/changed/);
  const stop={step:'cancelOffer',route,targetId:'alfred-offer'};
  const offline=req=>pool.bindAgentMove(1,'local',local,req,()=>[],()=> 'controller');
  const pendingStop=offline(stop);
  pendingStop();
  assert.throws(()=>offline({...stop,step:'freeze'}),/changed/);
  assert.throws(()=>offline({...stop,route:{...route,sourceHostId:'other'}}),/changed/);
  const remote=await connect('desk');
  assert.throws(()=>bind('another-client'),/changed/);
  bind()();
  const validate=bind();
  current={...entry,tier:'read_only'};
  assert.throws(validate,/changed/);
  current=entry;
  const send=req=>pool.sendPairedAlfred(1,'desk',remote,{id:8,cmd:'personal_transfer',args:{expectedHostId:'computer',request:req}},entry);
  assert.ok(send({step:'locations'}));
  assert.ok(send(request));
  assert.equal(send({step:'inspectRoute',route:{...route,destinationEndpointId:'wrong'}}),false);
  assert.equal(send({step:'inspect'}),false);
  assert.equal(writes.length,2);
  await connect('desk');
  assert.throws(validate,/changed/);
  const sameWindow=bind();
  await connect('local');
  assert.throws(sameWindow,/changed/);
  assert.throws(pendingStop,/changed/);
});

test('a managed desktop cannot relay a remote-to-remote move',async()=>{
  const pool=mod.createHostLinks({
    open:async()=>({localMovePolicy:()=>({hostId:'local',locations:false})}),emit(){},
  });
  const local=await pool.connect(1,'local');
  const bind=(gen,request)=>pool.bindAgentMove(1,'local',gen,request,()=>[],()=> 'desktop');
  const route={controller:'paired'};
  assert.throws(()=>bind(undefined,{step:'inspectRoute',route}),/changed/);
  assert.throws(()=>bind(local,{step:'freeze',approval:{route}}),/changed/);
  assert.throws(()=>bind(local,{step:'returnReceipt',route:{},targetId:'alfred-one'}),/changed/);
  bind(local,{step:'inspect'})();
});

test('return receipts use the exact local or paired source and keep both live links pinned', async () => {
  const {verifiedLink, checkWelcome} = await import('../desktop/hostIdentity.mjs');
  const hosts = ['pc', 'vps'].map(id => ({
    id, daemonHostId:id, hostEndpointId:id+'-pin', transport:'paired', tier:'full',
  }));
  const writes = [];
  const supportsReceipts = {};
  const pool = mod.createHostLinks({
    open:(id, handlers) => verifiedLink({
      remote:hosts.find(h => h.id === id), handlers, accept:w => checkWelcome(id, w),
      open:async callbacks => ({send(line) {
        const frame = JSON.parse(line);
        if (frame.cmd !== 'hello') return writes.push({id, frame});
        const capabilities = ['alfred_return_preview_v1','alfred_paired_setup_v1','alfred_agent_location_v1'];
        if (supportsReceipts[id]) capabilities.push('alfred_return_receipt_v1');
        callbacks.onLine(JSON.stringify({id:1, ok:{host_id:id, protocol:1, capabilities, access:{tier:'full'}}}));
      }, close(){}}),
    }), emit(){},
  });
  const gen = {};
  async function connect(id, receipts) {
    supportsReceipts[id] = receipts;
    gen[id] = await pool.connect(1, id);
    pool.send(1, id, gen[id], JSON.stringify({id:1, cmd:'hello'}));
  }
  const receipt = (source, destination, controller) => ({
    step:'returnReceipt', targetId:'alfred-one', route:{
      sourceHostId:source, sourceEndpointId:source+'-pin', sourceAssistantId:'agent',
      destinationHostId:destination, destinationEndpointId:destination+'-pin',
      clientEndpointId:'desktop', ...(controller && {controller}),
    },
  });
  const bind = (request, local) => pool.bindAgentMove(1, 'local', local ? gen.local : undefined,
    request, () => hosts, () => 'desktop');
  const frame = (request, id) => ({id:2, cmd:'personal_transfer', args:{request, ...(id && {expectedHostId:id})}});
  const send = (request, id) => pool.sendPairedAlfred(1, id, gen[id], frame(request, id), hosts.find(h => h.id === id));

  const local = receipt('local', 'vps');
  const returning = receipt('pc', 'local', 'destination');
  const paired = receipt('pc', 'vps', 'paired');
  await connect('local', true);
  await connect('pc', true);
  assert.throws(() => bind(local, true), /changed/);
  await connect('vps', false);
  const verify = bind(local, true);
  verify();
  pool.send(1, 'local', gen.local, JSON.stringify(frame(local)));
  for (const request of [returning, paired]) {
    bind(request, false)();
    assert.equal(send(request, 'pc'), true);
    assert.throws(() => bind(request, true), /changed/);
  }
  assert.throws(() => bind(local, false), /changed/);
  assert.throws(() => bind({...local, route:{...local.route, clientEndpointId:'other'}}, true), /changed/);
  assert.equal(send({...paired, route:{...paired.route, sourceEndpointId:'other'}}, 'pc'), false);
  await connect('vps', true);
  assert.throws(verify, /changed/);
  assert.equal(send(paired, 'vps'), false);
  assert.equal(send(local, 'vps'), false);
  await connect('local', false);
  assert.throws(() => bind(local, true), /changed/);
  bind(returning, false)();
  assert.equal(send(returning, 'pc'), true);
  await connect('pc', false);
  assert.equal(send(paired, 'pc'), false);
  assert.deepEqual(writes, [
    {id:'local', frame:frame(local)}, {id:'pc', frame:frame(returning,'pc')}, {id:'pc', frame:frame(paired,'pc')},
    {id:'pc', frame:frame(returning,'pc')},
  ]);
});

test('a remote source is bound to both verified links, or the signed receiving desktop',async()=>{
  const {verifiedLink,checkWelcome}=await import('../desktop/hostIdentity.mjs');
  const hosts=['pc','vps'].map(id=>({id,daemonHostId:id+'-host',hostEndpointId:id+'-pin',transport:'paired',tier:'full'}));
  const route={sourceHostId:'pc-host',sourceEndpointId:'pc-pin',destinationHostId:'vps-host',
    destinationEndpointId:'vps-pin',clientEndpointId:'desktop',controller:'paired'};
  const localRoute={...route,destinationHostId:'me',destinationEndpointId:'me-pin',controller:'destination'};
  const pool=mod.createHostLinks({
    open:(id,handlers)=>verifiedLink({
      remote:hosts.find(h=>h.id===id),handlers,accept:welcome=>checkWelcome(undefined,welcome),
      open:async callbacks=>({send(line){
        if(JSON.parse(line).cmd==='hello') callbacks.onLine(JSON.stringify({id:1,ok:{host_id:id==='local'?'me':id+'-host',
          protocol:1,capabilities:['alfred_return_preview_v1','alfred_paired_setup_v1','alfred_agent_location_v1'],access:{tier:'full'}}}));
      },close(){}}),
    }),emit(){},
  });
  async function connect(id) {
    const gen=await pool.connect(1,id);
    pool.send(1,id,gen,JSON.stringify({id:1,cmd:'hello'}));
    return gen;
  }
  const local=await connect('local');
  const bind=r=>pool.bindAgentMove(1,'local',local,{step:'inspectRoute',route:r},()=>hosts,()=> 'desktop');
  assert.throws(()=>bind(localRoute),/changed/);
  const source=await connect('pc');
  const verify=bind(localRoute);
  assert.throws(()=>bind(route),/changed/);
  await connect('vps');
  const both=bind(route);
  verify(); both();
  const allowed=r=>pool.sendPairedAlfred(1,'pc',source,{id:2,cmd:'personal_transfer',args:{
    expectedHostId:'pc-host',request:{step:'inspectRoute',route:r}}},hosts[0]);
  assert.equal(allowed(route),true);
  assert.equal(allowed(localRoute),true);
  assert.equal(allowed({...localRoute,controller:undefined}),false);
  assert.equal(allowed({...route,sourceEndpointId:'different'}),false);
  assert.throws(()=>bind({...route,clientEndpointId:'another'}),/changed/);
  hosts[1].tier='chat';
  assert.throws(both,/changed/);
  verify();
  hosts[1].tier='full';
  await connect('pc');
  assert.throws(verify,/changed/);
  assert.throws(both,/changed/);
});
