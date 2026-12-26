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
  const send = (gen,message=frame,current=saved) => pool.sendPairedMessage(1,'vps',gen,message,current);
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
      else pool.sendPairedMessage(1,'qa',gen,frame,current);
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
