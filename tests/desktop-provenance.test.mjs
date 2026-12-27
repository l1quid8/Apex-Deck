import { channel } from '../desktop/channel.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { printGrantConfirmation } from '../desktop/printGrantConfirmation.mjs';
const mod=await import('../desktop/provenance.mjs').catch(()=>({}));

test('native print grant confirmation preserves all four expiry and run limit choices', () => {
  const args = { folder: '/work', agent: 'editor', allow: ['edit:docs/**'], profileKey: 'profile' };
  const expires = Date.now() + 86_400_000;
  for (const expiresAt of [expires, null]) {
    for (const maxRuns of [3, null]) {
      const prompt = printGrantConfirmation({ cmd: 'print_grant_create', args: { ...args, expiresAt, maxRuns } });
      assert.equal(prompt.detail.includes('Never expires'), expiresAt === null);
      assert.equal(prompt.detail.includes('Unlimited runs'), maxRuns === null);
      assert.equal(prompt.detail.includes('until you revoke it'), expiresAt === null && maxRuns === null);
      assert.equal(prompt.buttons[prompt.defaultId], 'Cancel');
      assert.equal(prompt.buttons[prompt.cancelId], 'Cancel');
      assert.match(prompt.detail, /edit:docs\/\*\*/);
    }
  }
  for (const partial of [{ expiresAt: null }, { maxRuns: null }, { maxRuns: 0, expiresAt: null }]) {
    assert.throws(() => printGrantConfirmation({ cmd: 'print_grant_create', args: { ...args, ...partial } }));
  }
  for (const [rule, effect] of [['full', 'anywhere your account has access'], ['run:npm test', 'can access other files']]) {
    const prompt = printGrantConfirmation({
      cmd: 'print_grant_create', args: { ...args, allow: [rule], expiresAt: null, maxRuns: 1 },
    });
    assert.ok(prompt.detail.includes(effect));
  }
  const revoke = printGrantConfirmation({ cmd: 'print_grant_revoke', args: { id: 'g_1' } });
  assert.match(revoke.detail, /g_1/);
  assert.equal(revoke.buttons[revoke.defaultId], 'Cancel');
});

test('every host command requiring provenance enters desktop attestation',()=>{
  const source=readFileSync(new URL('../crates/apex-host/src/command.rs',import.meta.url),'utf8');
  const body=source.match(/pub fn policy\(&self\) -> Policy \{([\s\S]*?)\n    \}/)?.[1];
  assert.ok(body,'locate the exhaustive host policy boundary');
  const policies=new Map([...source.matchAll(/pub const ([A-Z_]+): Policy = Policy \{ provenance: (true|false),/g)].map(([,name,flag])=>[name,flag==='true']));
  assert.ok([...policies.values()].includes(true),'locate protected policy constants');
  const variants=[];
  for(const [,pattern,policy] of body.replace(/\/\/[^\n]*/g,'').matchAll(/([^,]+)=>\s*Policy::([A-Z_]+)/g)){
    assert.ok(policies.has(policy),`known provenance policy ${policy}`);
    if(policies.get(policy)) variants.push(...[...pattern.matchAll(/\b([A-Z][A-Za-z0-9_]*)\s*\{/g)].map(([,variant])=>variant));
  }
  const commands=variants.map(variant=>variant.replace(/[A-Z]/g,(letter,index)=>(index?'_':'')+letter.toLowerCase()));
  assert.ok(commands.length>0,'extract the protected host variants');
  assert.deepEqual(commands.filter(cmd=>!mod.needsAttestation(cmd,false)),[],'host-protected commands must receive installed UI receipts');
  const broker=readFileSync(new URL('../crates/apex-provenance/src/lib.rs',import.meta.url),'utf8');
  const brokerBody=broker.match(/pub fn protected\(name: &str\) -> bool \{([\s\S]*?)\n\}/)?.[1];
  assert.ok(brokerBody,'locate the broker provenance boundary');
  const brokerCommands=new Set([...brokerBody.matchAll(/"([a-z_]+)"/g)].map(([,cmd])=>cmd));
  assert.deepEqual(commands.filter(cmd=>!brokerCommands.has(cmd)),[],'host-protected commands must be accepted by the broker');
});

test('approval grants, permission edits, trash and action labels bind exact signed submissions',async()=>{
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  assert.ok(mod.protectedCommands.has('computer_set_app_prompts'));
  assert.equal(mod.needsAttestation('computer_set_app_prompts',false),true);
  const frames=[
    {id:31,cmd:'personal_decide_always',args:{assistantId:'alfred',requestId:'approval-request',decisionId:'decision-1',paramsHash:'params-hash',expectedRevision:7,capability:'commandRun',scope:{kind:'project',host:'mac',cwd:'/project'}}},
    {id:32,cmd:'personal_permission_set',args:{assistantId:'alfred',expectedRevision:8,capability:'commandRun',scope:{kind:'allProjects'},mode:'always',delegate:false}},
    {id:33,cmd:'room_set_trashed',args:{id:'thread-1',trashed:true}},
    {id:34,cmd:'computer_set_action_labels',args:{enabled:true}},
    {id:35,cmd:'computer_set_app_prompts',args:{skip:true}},
    {id:36,cmd:'print_grant_create',args:{folder:'/work',agent:'writer',profileKey:'profile',allow:['edit:docs/**'],expiresAt:null,maxRuns:null}},
    {id:37,cmd:'print_grant_revoke',args:{id:'g_1'}},
  ];
  const response=command=>{
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command,key:'k'}});
    return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
  };
  for(const frame of frames){
    let issued;
    const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
      assert.equal(request.op,'issue');assert.equal(request.dataDir,'/data');
      issued=request.command;return response(issued);
    }});
    assert.equal(result.cmd,'provenance_execute',`${frame.cmd} must be attested`);
    assert.equal(result.id,frame.id);
    assert.equal(issued.cmd,frame.cmd);assert.deepEqual(issued.args,frame.args);
    if(frame.cmd==='personal_decide_always') assert.equal(issued.provenanceRequestId,undefined,'atomic approval retries use the original requestId');
    else assert.match(issued.provenanceRequestId,/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
    assert.deepEqual(JSON.parse(result.args.receipt.payload).receipt.command,issued);
    await assert.rejects(mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>response({...request.command,args:{...request.command.args,expectedRevision:99}})}),/Receipt does not match/);
    await assert.rejects(mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>response({...request.command,provenanceRequestId:'another-submission'})}),/Receipt does not match/);
    if(frame.cmd==='personal_decide_always'){
      assert.deepEqual(await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>response(request.command)}),result,'the same atomic approval keeps its signed request identity');
      for(const change of [{scope:{kind:'allProjects'}},{requestId:'other-request'}]){
        await assert.rejects(mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>response({...request.command,args:{...request.command.args,...change}})}),/Receipt does not match/);
      }
    }
  }
});

test('provenance wrapper binds actual command and rejects a substituted signed response',async()=>{
  assert.equal(typeof mod.attestFrame,'function');
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const frame={id:5,cmd:'personal_send',args:{assistantId:'a',requestId:'r',text:'hello'}};
  function response(command){
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command,key:'k'}});
    return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
  }
  const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async()=>response({cmd:frame.cmd,args:frame.args})});
  assert.equal(result.cmd,'provenance_execute');assert.equal(result.id,5);
  const checked = {...frame, cmd:'personal_send_checked', args:{...frame.args,expectedHostId:'owner',afterEvent:8}};
  const guarded = await mod.attestFrame(checked,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
    assert.deepEqual(request.command,{cmd:checked.cmd,args:checked.args});
    return response(request.command);
  }});
  assert.equal(guarded.cmd,'provenance_execute');
  for (const replacement of [{expectedHostId:'other'}, {afterEvent:12}]) {
    await assert.rejects(mod.attestFrame(checked,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>
      response({...request.command,args:{...request.command.args,...replacement}})}));
  }
  await assert.rejects(mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async()=>response({cmd:'personal_send',args:{...frame.args,text:'other'}})}));
});
test('ordinary commands retain Full access transport and are not signed',async()=>{
  assert.equal(typeof mod.attestFrame,'function');
  const frame={id:2,cmd:'mod_process_run',args:{argv:['git','status']}};
  // uid is explicit: attestFrame's default reads process.getuid(), which Windows
  // does not have. A command that is not a human intent never reaches the receipt.
  assert.deepEqual(await mod.attestFrame(frame,{uid:501,issue:()=>assert.fail('not a human intent')}),frame);
});
test('packaged provenance refuses code injection switches and development URLs',()=>{
  assert.equal(typeof mod.assertTrustedStartup,'function');
  assert.throws(()=>mod.assertTrustedStartup(true,['app','--remote-debugging-port=9222'],{}));
  assert.throws(()=>mod.assertTrustedStartup(true,['app','-remote-debugging-port=9222'],{},'win32'));
  for(const name of ['apex_daemon_bin','Apex_Deck_Dev_Url','electron_run_as_node','node_options'])assert.throws(()=>mod.assertTrustedStartup(true,['app'],{[name]:'x'},'win32'),undefined,name);
  assert.doesNotThrow(()=>mod.assertTrustedStartup(true,['app'],{apex_deck_data_dir:'/iso'},'win32'));
  assert.throws(()=>mod.assertTrustedStartup(true,['app','/remote-debugging-port=9222'],{},'win32'));
  assert.doesNotThrow(()=>mod.assertTrustedStartup(true,['app','C:\\work\\project'],{},'win32'));
  assert.throws(()=>mod.assertTrustedStartup(true,['app'],{APEX_DECK_DEV_URL:'http://localhost:5173'}));
  assert.throws(()=>mod.assertTrustedStartup(true,['app'],{NODE_OPTIONS:'--require=/tmp/x'}));
  assert.doesNotThrow(()=>mod.assertTrustedStartup(true,['app'],{APEX_DECK_DATA_DIR:'/tmp/isolated-apex'}));
  assert.throws(()=>mod.assertTrustedStartup(true,['app'],{APEX_DECK_DATA_DIR:'relative'}));
  assert.doesNotThrow(()=>mod.assertTrustedStartup(false,['app'],{APEX_DECK_DEV_URL:'http://localhost:5173'}));
});

test('Linux accepts the Wayland desktop Ozone hint and nothing else from Electron',()=>{
  for (const value of ['auto','wayland']) {
    assert.doesNotThrow(()=>mod.assertTrustedStartup(true,['app'],{ELECTRON_OZONE_PLATFORM_HINT:value},'linux'),value);
  }
  // x11 would expose the trusted UI to same-user X clients on a Wayland host.
  for (const value of ['x11','Wayland',' wayland','wayland --remote-debugging-port=9222']) {
    assert.throws(()=>mod.assertTrustedStartup(true,['app'],{ELECTRON_OZONE_PLATFORM_HINT:value},'linux'),undefined,value);
  }
  for (const platform of ['darwin','win32']) {
    assert.throws(()=>mod.assertTrustedStartup(true,['app'],{ELECTRON_OZONE_PLATFORM_HINT:'wayland'},platform),undefined,platform);
  }
  assert.throws(()=>mod.assertTrustedStartup(true,['app'],{ELECTRON_RUN_AS_NODE:'1'},'linux'));
  assert.throws(()=>mod.assertTrustedStartup(true,['app'],{ELECTRON_OZONE_PLATFORM_HINT:'wayland',ELECTRON_RUN_AS_NODE:'1'},'linux'));
});

test('only the exact inert Windows installer update marker is accepted',()=>{
  assert.doesNotThrow(()=>mod.assertTrustedStartup(true,['app','--updated'],{},'win32'));
  for (const flag of ['--updated=true','--Updated','-updated','/updated','--remote-debugging-port=9222']) {
    assert.throws(()=>mod.assertTrustedStartup(true,['app',flag],{},'win32'),undefined,flag);
  }
  assert.throws(()=>mod.assertTrustedStartup(true,['app','--updated','--remote-debugging-port=9222'],{},'win32'));
  for (const platform of ['darwin','linux']) assert.throws(()=>mod.assertTrustedStartup(true,['app','--updated'],{},platform));
  assert.throws(()=>mod.assertTrustedStartup(true,['app','--updated'],{APEX_UPDATE_FILE:'C:/cache/update.exe'},'win32'),'temporary updater variables remain forbidden in the app');
});

test('delivery IDs stay outside strict command argument objects',async()=>{
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const frame={id:7,cmd:'personal_workspace_configure',args:{assistantId:'a',expectedRevision:2}};
  let issued;
  await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
    issued=request.command;
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:issued,key:'k'}});
    return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
  }});
  assert.deepEqual(issued.args,frame.args);
  assert.match(issued.provenanceRequestId,/^[a-f0-9-]{36}$/);
});

test('legacy import apply is a protected UI intent; its preview and history are not',async()=>{
  assert.ok(mod.protectedCommands.has('legacy_import_apply'));
  assert.ok(!mod.protectedCommands.has('legacy_import_preview'));
  assert.ok(!mod.protectedCommands.has('legacy_import_history'));
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const frame={id:9,cmd:'legacy_import_apply',args:{snapshot:'20261022-101501',sources:{'assistant-tasks-v1.json':'ab'}}};
  let issued;
  const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
    issued=request.command;
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:issued,key:'k'}});
    return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
  }});
  assert.equal(result.cmd,'provenance_execute');
  assert.deepEqual(issued.args,frame.args);
  assert.match(issued.provenanceRequestId,/^[a-f0-9-]{36}$/);
  const preview={id:10,cmd:'legacy_import_preview',args:{}};
  assert.deepEqual(await mod.attestFrame(preview,{uid:501,issue:()=>assert.fail('preview is read-only')}),preview);
});

test('explicit project delegation is signed with its exact brief, worker and project',async()=>{
  assert.ok(mod.protectedCommands.has('personal_project_delegate_ui'));
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const frame={id:11,cmd:'personal_project_delegate_ui',args:{assistantId:'a',project:{hostId:'host',workspaceId:'w',cwd:'/repo'},sourceEventId:'',delegationId:'d',brief:'Inspect login',destination:{threadId:'thread',workers:['worker'],newThread:false},mode:'read_only',expectedRevision:3}};
  let issued;
  const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
    issued=request.command;
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:issued,key:'k'}});
    return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
  }});
  assert.equal(result.cmd,'provenance_execute');
  assert.equal(issued.cmd,'personal_project_delegate_ui');
  assert.deepEqual(issued.args,frame.args);
});

test('task actions use stable distinct action-qualified submissions at the same task revision',async()=>{
 const {publicKey,privateKey}=generateKeyPairSync('ed25519');const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);const issued=[];
 const signRequest=async request=>{issued.push(request.command);const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:request.command,key:'k'}});return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};};
 for(const action of ['retry','cancel','retry'])await mod.attestFrame({id:20,cmd:'assistant_task_action',args:{taskId:'task-1',revision:2,action}},{dataDir:'/data',uid:501,publicKey:raw,issue:signRequest});
 assert.equal(issued[0].provenanceRequestId,'task-action:retry');assert.equal(issued[1].provenanceRequestId,'task-action:cancel');assert.deepEqual(issued[0],issued[2]);
});

test('only revised startup checks request the versioned content-bound submission format',async()=>{
 const {publicKey,privateKey}=generateKeyPairSync('ed25519');const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);const issued=[];
 const signRequest=async request=>{issued.push(request.command);const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:request.command,key:'k'}});return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};};
 for(const action of ['revise_startup','approve']){
  const args={taskId:'task-1',revision:2,action,owner:{hostId:'host',workspaceId:'project',cwd:'/project',conversationId:'monitor'},mode:'isolated',destination:{threadId:'worker-a',workers:['worker'],newThread:false}};
  await mod.attestFrame({id:20,cmd:'assistant_task_action',args},{dataDir:'/data',uid:501,publicKey:raw,issue:signRequest});
  assert.deepEqual(issued.at(-1).args,args,'the entire submitted plan remains exactly signed');
 }
 assert.equal(issued[0].provenanceRequestId,'task-action:revise_startup:content-v1');
 assert.equal(issued[1].provenanceRequestId,'task-action:approve');
});

test('device grants and pairing approval bind exact installed UI receipts', async()=>{
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  for(const cmd of ['devices_add','pair_approve']) {
    const frame={id:1,cmd,args:{id:'phone',label:'Phone'}};
    let issued;
    const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
      issued=request.command;
      const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command:issued,key:'k'}});
      return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
    }});
    assert.equal(result.cmd,'provenance_execute'); assert.equal(issued.cmd,cmd); assert.deepEqual(issued.args,frame.args);
  }
});

test('remote device management reaches the host while local Mac grants require attestation', () => {
  for (const cmd of ['devices_add', 'pair_approve']) {
    assert.equal(mod.needsAttestation(cmd, false), true, `${cmd} on this Mac`);
    assert.equal(mod.needsAttestation(cmd, true), false, `${cmd} on a remote host`);
  }
  assert.equal(mod.needsAttestation('assistant_message', true), true);
  // Search Deck: this Mac signs for its own daemon; a remote machine checks the connection itself.
  assert.equal(mod.needsAttestation('search_open', false), true);
  assert.equal(mod.needsAttestation('search_open', true), false);
  for (const cmd of ['project_triage_queue','project_triage_diff','project_triage_review','project_triage_feedback','project_triage_reviewers','project_triage_dispatch_review','project_triage_merge','project_triage_ready']) {
    assert.equal(mod.needsAttestation(cmd, false), true);
    assert.equal(mod.needsAttestation(cmd, true), false);
  }
  // The grant is the connection, so the searches themselves carry no receipt anywhere.
  for (const cmd of ['search', 'search_cancel']) for (const remote of [false, true]) assert.equal(mod.needsAttestation(cmd, remote), false, cmd);
  assert.equal(mod.needsAttestation('room_create', true), false);
  assert.equal(mod.needsAttestation('room_create', false), true);
  assert.equal(mod.needsAttestation('sub_thread_create', false), true);
  assert.equal(mod.needsAttestation('sub_thread_create', true), false);
  assert.equal(mod.needsAttestation('linked_thread_query', false), true);
  assert.equal(mod.needsAttestation('linked_thread_query', true), false);
  assert.equal(mod.needsAttestation('devices_revoke', false), false);
});

test('malformed remote commands cannot crash the desktop admission route', () => {
  for (const cmd of [undefined, null, {}, []]) assert.equal(mod.needsAttestation(cmd, true), false);
});

test('Windows receipt admission uses native authority identity without a POSIX UID', async () => {
  const {publicKey, privateKey} = generateKeyPairSync('ed25519');
  const raw = publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const frame = {id:81,cmd:'personal_send',args:{assistantId:'a',requestId:'windows-1',text:'hello'}};
  const options = {platform:'win32', uid:undefined, dataDir:'C:\\Users\\test\\AppData\\Roaming\\Apex Deck',
    identity:async () => ({uid:0, dataDir:'C:/Users/test/AppData/Roaming/Apex Deck', publicKey:raw.toString('base64')}),
    issue:async request => {
      const payload = JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:0,dataDir:request.dataDir,command:request.command,key:'k'}});
      return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};
    }};
  const result = await mod.attestFrame(frame, options);
  assert.equal(result.cmd,'provenance_execute');
  const payload = JSON.parse(result.args.receipt.payload);
  assert.equal(payload.receipt.dataDir,'C:/Users/test/AppData/Roaming/Apex Deck');
  await assert.rejects(mod.attestFrame(frame,{...options,identity:async()=>{throw new Error('untrusted authority key');}}),/untrusted authority key/);
});

test('Windows transport does not disclose a submission to an unauthenticated pipe', async () => {
  const net = await import('node:net');
  const {tmpdir} = await import('node:os');
  const path = await import('node:path');
  const endpoint = process.platform==='win32' ? `\\\\.\\pipe\\apex-auth-test-${process.pid}` : path.join('/tmp',`apex-auth-${process.pid}.sock`);
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const received=[];
  const server=net.createServer(socket=>socket.on('data',data=>{
    received.push(JSON.parse(data.toString()));
    const payload=JSON.stringify({domain:channel.DOMAIN,kind:'hello',nonce:'wrong-challenge'});
    socket.write(JSON.stringify({payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')})+'\n');
  }));
  await new Promise(resolve=>server.listen(endpoint,resolve));
  try{
    await assert.rejects(mod.issue({op:'issue',command:{text:'private human text'}},{endpoint,platform:'win32',publicKey:raw}),/challenge|authentication/i);
    assert.equal(received.length,1);
    assert.equal(received[0].op,'hello');
    assert.equal(received[0].command,undefined);
  }finally{await new Promise(resolve=>server.close(resolve));}
});

test('Windows transport authenticates the pipe before delivering an exactly bound receipt', async () => {
  const net=await import('node:net');const {tmpdir}=await import('node:os');const path=await import('node:path');
  const endpoint=process.platform==='win32'?`\\\\.\\pipe\\apex-auth-success-${process.pid}`:path.join('/tmp',`apex-auth-ok-${process.pid}.sock`);
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const seen=[];
  const server=net.createServer(socket=>{
    let buffer='';socket.on('data',data=>{buffer+=data;while(buffer.includes('\n')){
      const end=buffer.indexOf('\n');const request=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);seen.push(request.op);
      const value=request.op==='hello'?{domain:channel.DOMAIN,kind:'hello',nonce:request.nonce}:{domain:channel.DOMAIN,kind:'submission',receipt:{uid:0,dataDir:request.dataDir,command:request.command,key:'k'}};
      const payload=JSON.stringify(value);socket.write(JSON.stringify({payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')})+'\n');
    }});
  });
  await new Promise(resolve=>server.listen(endpoint,resolve));
  try{
    const frame={id:82,cmd:'personal_send',args:{assistantId:'a',requestId:'win-2',text:'hello'}};
    const result=await mod.attestFrame(frame,{platform:'win32',dataDir:'C:/data',identity:async()=>({uid:0,dataDir:'C:/data',publicKey:raw.toString('base64')}),issue:(request,options)=>mod.issue(request,{...options,endpoint})});
    assert.deepEqual(seen,['hello','issue']);assert.equal(result.cmd,'provenance_execute');
    assert.deepEqual(JSON.parse(result.args.receipt.payload).receipt.command,{cmd:'personal_send',args:frame.args});
  }finally{await new Promise(resolve=>server.close(resolve));}
});

test('update requests carry only the package facts and accept only a matching signed receipt', async () => {
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const update={version:'0.9.1',package:'/Users/a/Library/Caches/dev.apexdeck.desktop/updates/0.9.1/Apex-Deck-0.9.1-arm64.pkg',sha256:'f'.repeat(64),size:42,...(channel.nightly?{buildNumber:42}:{})};
  const id='12345678-1234-4234-8234-123456789abc';
  const reply=(fields)=>{const payload=JSON.stringify({domain:channel.DOMAIN,kind:'update',uid:501,id,version:'0.9.1',...fields});return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};};
  let sent;
  assert.equal(await mod.requestUpdate(update,{uid:501,publicKey:raw,issue:async(request)=>{sent=request;return reply({});}}),id);
  assert.deepEqual(sent,{op:'update_install',...update});
  for (const fields of [{uid:502},{version:'0.9.2'},{kind:'submission'},{id:'../../x'}]) {
    await assert.rejects(mod.requestUpdate(update,{uid:501,publicKey:raw,issue:async()=>reply(fields)}));
  }
  const forged=reply({});forged.payload=forged.payload.replace('0.9.1','0.9.1 ');
  await assert.rejects(mod.requestUpdate(update,{uid:501,publicKey:raw,issue:async()=>forged}),/signature/);
  await assert.rejects(mod.requestUpdate(update,{uid:501,publicKey:raw,issue:async()=>{throw new Error('Only the installed Apex Deck app can install updates');}}),/installed Apex Deck/);
});

test('permanent project task deletion requires exact UI attestation',()=>{
  assert.equal(mod.needsAttestation('project_task_lifecycle'),true);
  assert.equal(mod.needsAttestation('project_task_lifecycle',true),true);
});

test('human todo edits require protected UI attestation',()=>{
  assert.equal(mod.needsAttestation('personal_todo'),true);
});

test('handoff selections and controls attest one stable request and reject changed signed bindings',async()=>{
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const response=command=>{const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command,key:'k'}});return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};};
  for(const cmd of ['personal_handoff_select','personal_handoff_control']){
    const frame={id:91,cmd,args:{assistantId:'a',requestId:'handoff-1',taskId:'task-1',expectedTaskRevision:7,action:'stop'}};
    const issued=[];
    const options={dataDir:'/data',uid:501,publicKey:raw,issue:async r=>{issued.push(r.command);return response(r.command);}};
    const first=await mod.attestFrame(frame,options),second=await mod.attestFrame(frame,options);
    assert.equal(first.cmd,'provenance_execute');
    assert.deepEqual(issued[0],issued[1],'retry uses same signed request identity');
    assert.equal(issued[0].provenanceRequestId,undefined);
    assert.deepEqual(first,second);
    await assert.rejects(mod.attestFrame(frame,{...options,issue:async r=>response({...r.command,args:{...r.command.args,assistantId:'other'}})}),/does not match/);
  }
});


test('shared agent, provider setup, and backend lifecycle intents bind exact protected submissions', async () => {
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({type:'spki',format:'der'}).subarray(-32);
  const response=command=>{const payload=JSON.stringify({domain:channel.DOMAIN,kind:'submission',receipt:{uid:501,dataDir:'/data',command,key:'k'}});return {payload,signature:sign(null,Buffer.from(payload),privateKey).toString('base64')};};
  for (const [cmd,args] of [
    ['agent_profile_save',{handle:'null',name:'Null',provider:'codex',instructions:'shared agent',access:'ask',expectedRevision:2}],
    ['provider_setup_begin',{provider:'codex',method:'reuse'}],
    ['backend_stop',{bootId:'shared-boot'}],
  ]) {
    assert.equal(mod.needsAttestation(cmd,false),true,cmd);
    const frame={id:51,cmd,args};
    const result=await mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>{
      assert.equal(request.command.cmd,cmd);
      assert.deepEqual(request.command.args,args);
      assert.match(request.command.provenanceRequestId,/^[a-f0-9-]{36}$/);
      return response(request.command);
    }});
    assert.equal(result.cmd,'provenance_execute');
    await assert.rejects(mod.attestFrame(frame,{dataDir:'/data',uid:501,publicKey:raw,issue:async request=>response({...request.command,args:{...args,substituted:true}})}),/Receipt does not match/);
  }
});

test('a journal that went missing on Windows is reported with its own advice, not as a repair', () => {
  const source = readFileSync(new URL('../crates/apex-provenance/src/journal_head.rs', import.meta.url), 'utf8');
  const refusal = /true => Err\("([^"]+)"/.exec(source)[1];
  assert.match(refusal, /restore it from a backup/);
  assert.equal(mod.windowsIdentityError(`apex-provenance: ${refusal}\r\n`).message, refusal);
  for (const other of ['', undefined, 'apex-provenance: Authority request timed out\r\n'])
    assert.match(mod.windowsIdentityError(other).message, /Repair the Apex Deck installation/);
});

test('this desktop forwards only the pinned paired-Full command set under its own saved tier rule and refuses left-out, unknown, non-Full and SSH commands', () => {
  // The receiving daemon no longer stores a Full/Chat tier per device; tier === 'full'
  // is Deck's own rule over the host record saved on this desktop.
  const pairedFull = { id: 'h-full', transport: 'paired', tier: 'full', name: 'VPS', hostEndpointId: 'a'.repeat(64), addrs: [], daemonHostId: 'vps-1' };
  const pairedChat = { ...pairedFull, id: 'h-chat', tier: 'chat' };
  const pairedReadOnly = { ...pairedFull, id: 'h-ro', tier: 'read_only' };
  const pairedMissingTier = { id: 'h-notier', transport: 'paired', name: 'VPS', hostEndpointId: 'a'.repeat(64), addrs: [], daemonHostId: 'vps-1' };
  const pairedUnknownTier = { ...pairedFull, id: 'h-unknown', tier: 'admin' };
  const pairedWrongCase = { ...pairedFull, id: 'h-case', tier: 'FULL' };
  const protoSpoof = Object.create(pairedFull);
  const sshHost = { id: 'h-ssh', name: 'VPS', ssh: 'me@vps', command: 'apex-daemon' };

  const pinnedPairedFullCommands = [
    'personal_send',
    'personal_decide_always',
    'personal_decide',
    'personal_create',
    'personal_configure',
    'personal_workspace_configure',
    'personal_handoff_select',
    'personal_handoff_control',
    'personal_project_delegate',
    'personal_project_delegate_ui',
    'personal_project_propose_ui',
    'personal_avatar_generate',
    'personal_avatar_cancel',
    'personal_permission_set',
    'personal_rule_add',
    'personal_rule_remove',
    'personal_machine_link',
    'personal_machine_unlink',
    'personal_machine_claim',
    'personal_pause',
    'personal_cancel',
    'personal_task_lifecycle',
    'personal_todo',
    'personal_archive',
    'personal_reply_cancel',
    'personal_schedule_cancel',
    'personal_memory_add',
    'personal_memory_correct',
    'personal_memory_forget',
    'project_memory_save',
    'project_memory_forget',
    'project_memory_stage',
    'project_memory_promote',
  ];
  const leftOutPersonalCommands = [
    'personal_admin_trust_set',
    'personal_admin_execute',
    'personal_admin_undo',
    'personal_ship',
    'personal_sendblue_configure',
    'personal_sendblue_test',
    'personal_sendblue_disconnect',
    'personal_machine_allow',
  ];

  assert.deepEqual(
    [...mod.pairedFullRemoteCommands].sort(),
    [...pinnedPairedFullCommands].sort(),
    'pairedFullRemoteCommands must stay pinned to the reviewed allowlist',
  );
  assert.doesNotMatch(mod.REMOTE_PROTECTED_REFUSAL, /pair this machine/i, 'refused-by-design message must not tell the user to pair');

  for (const cmd of pinnedPairedFullCommands) {
    assert.ok(mod.protectedCommands.has(cmd), `${cmd} is a protected command`);
    assert.equal(mod.needsAttestation(cmd, true, pairedFull), false, `${cmd} passes for desktop saved paired Full host`);
    assert.equal(mod.needsAttestation(cmd, false, pairedFull), true, `${cmd} still requires local attestation`);
    for (const [label, host] of [
      ['paired chat', pairedChat],
      ['paired read_only', pairedReadOnly],
      ['paired missing tier', pairedMissingTier],
      ['paired unknown tier', pairedUnknownTier],
      ['paired uppercase tier', pairedWrongCase],
      ['prototype-inherited host', protoSpoof],
      ['ssh', sshHost],
      ['null host', null],
      ['undefined host', undefined],
    ]) {
      assert.equal(mod.needsAttestation(cmd, true, host), true, `${cmd} must be refused for ${label}`);
    }
    assert.equal(mod.remoteProtectedError(cmd, sshHost), mod.ALFRED_NEEDS_PAIRING, `${cmd} SSH refusal`);
    assert.ok(mod.ALFRED_NEEDS_PAIRING.startsWith('Pair this machine to use Alfred on it.'));
    assert.match(mod.ALFRED_NEEDS_PAIRING, /cannot prove the Apex Deck app is asking/);
    assert.equal(mod.remoteProtectedError(cmd, null), mod.ALFRED_NEEDS_PAIRING);
    assert.equal(mod.remoteProtectedError(cmd, protoSpoof), mod.ALFRED_NEEDS_PAIRING);
    for (const nonFull of [pairedChat, pairedReadOnly, pairedMissingTier, pairedUnknownTier, pairedWrongCase]) {
      assert.equal(mod.remoteProtectedError(cmd, nonFull), mod.ALFRED_NEEDS_FULL_ACCESS, `${cmd} non-full paired refusal`);
    }
  }

  for (const cmd of leftOutPersonalCommands) {
    assert.equal(mod.pairedFullRemoteCommands.has(cmd), false, `${cmd} must stay out of pairedFullRemoteCommands`);
    assert.equal(mod.needsAttestation(cmd, true, pairedFull), true, `${cmd} stays refused on paired Full`);
    assert.equal(mod.needsAttestation(cmd, true, sshHost), true, `${cmd} stays refused on SSH`);
    assert.equal(mod.needsAttestation(cmd, false), true, `${cmd} still requires local attestation`);
    assert.equal(mod.remoteProtectedError(cmd, pairedFull), mod.REMOTE_PROTECTED_REFUSAL, `${cmd} refused-by-design message on paired Full`);
    assert.equal(mod.remoteProtectedError(cmd, sshHost), mod.REMOTE_PROTECTED_REFUSAL, `${cmd} refused-by-design message on SSH`);
    assert.doesNotMatch(mod.remoteProtectedError(cmd, sshHost), /pair this machine/i, `${cmd} must not say pair this machine`);
  }

  // A newly added protected personal_* command fails closed unless explicitly allowlisted.
  mod.protectedCommands.add('personal_something_new');
  try {
    assert.equal(mod.needsAttestation('personal_something_new', false), true);
    assert.equal(mod.needsAttestation('personal_something_new', true, pairedFull), true, 'invented personal_* command must stay refused on paired Full');
    assert.equal(mod.needsAttestation('personal_something_new', true, sshHost), true, 'invented personal_* command must stay refused on SSH');
    assert.equal(mod.remoteProtectedError('personal_something_new', pairedFull), mod.REMOTE_PROTECTED_REFUSAL);
    assert.equal(mod.remoteProtectedError('personal_something_new', sshHost), mod.REMOTE_PROTECTED_REFUSAL);
    assert.doesNotMatch(mod.remoteProtectedError('personal_something_new', sshHost), /pair this machine/i);
  } finally {
    mod.protectedCommands.delete('personal_something_new');
  }

  const otherRemoteProtected = [...mod.protectedCommands].filter(
    (cmd) => mod.needsAttestation(cmd, true) && !mod.pairedFullRemoteCommands.has(cmd) && !leftOutPersonalCommands.includes(cmd),
  );
  for (const required of ['assistant_message', 'assistant_task_action', 'project_task_lifecycle', 'agent_profile_save', 'provider_setup_begin', 'backend_stop', 'computer_set_enabled', 'chat_promote', 'legacy_import_apply', 'print_grant_create', 'print_grant_revoke']) {
    assert.ok(otherRemoteProtected.includes(required), `expected ${required} in other protected remote commands`);
  }
  for (const cmd of otherRemoteProtected) {
    assert.equal(mod.needsAttestation(cmd, true, pairedFull), true, `${cmd} stays refused even on paired Full`);
    assert.equal(mod.needsAttestation(cmd, true, sshHost), true, `${cmd} stays refused on SSH`);
    assert.equal(mod.remoteProtectedError(cmd, pairedFull), mod.REMOTE_PROTECTED_REFUSAL, `${cmd} refused-by-design message`);
    assert.doesNotMatch(mod.remoteProtectedError(cmd, sshHost), /pair this machine/i, `${cmd} must not say pair this machine`);
  }
});

test('desktop main daemon:send enforces this desktop\'s own saved host and tier rule, never the window message, and keeps local/print/refused-by-design guards', async () => {
  const source = readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const start = "ipcMain.on('daemon:send', async (event, hostId, gen, line) => {";
  const end = "\n});\nipcMain.on('daemon:close'";
  const from = source.indexOf(start);
  const to = source.indexOf(end, from);
  assert.ok(from !== -1 && to !== -1, 'locate daemon:send handler in desktop/main.mjs');
  const body = source.slice(from + start.length, to);

  // Saved records on this desktop; tier === 'full' is checked locally by Deck itself.
  const savedHosts = new Map([
    ['h-full', { id: 'h-full', transport: 'paired', tier: 'full', name: 'VPS' }],
    ['h-chat', { id: 'h-chat', transport: 'paired', tier: 'chat', name: 'VPS Chat' }],
    ['h-ro', { id: 'h-ro', transport: 'paired', tier: 'read_only', name: 'VPS RO' }],
    ['h-notier', { id: 'h-notier', transport: 'paired', name: 'VPS No Tier' }],
    ['h-unknown', { id: 'h-unknown', transport: 'paired', tier: 'owner', name: 'VPS Unknown' }],
    ['h-ssh', { id: 'h-ssh', name: 'VPS SSH', ssh: 'me@vps', command: 'apex-daemon' }],
  ]);
  const forwarded = [];
  const replies = [];
  let localAttested = 0;

  const handler = new Function(
    'fromUi', 'LOCAL', 'LOCAL_NAME', 'printGrantMutations', 'linuxSaves', 'remoteHost',
    'needsAttestation', 'remoteProtectedError', 'plan', 'fs', 'dataFolder', 'bin', 'dataDir',
    'devTest', 'app', 'repo', 'callDaemon', 'socketFile', 'deckWindow', 'path', 'dialog',
    'printGrantConfirmation', 'attestFrame', 'links',
    `return async (event, hostId, gen, line) => {${body}};`,
  )(
    () => true,
    'local',
    'This Mac',
    mod.printGrantMutations,
    null,
    (id) => savedHosts.get(id) ?? null,
    mod.needsAttestation,
    mod.remoteProtectedError,
    { protectedSubmissionError: null, scope: { role: 'app' }, dataDir: '/data' },
    { realpathSync: (p) => p, promises: { realpath: async (p) => p } },
    async () => '/data',
    'apex-daemon',
    '/data',
    { hmrSelected: () => false, selected: () => false },
    { isPackaged: true },
    '/repo',
    async () => ({}),
    async () => '/sock',
    () => ({ win: {} }),
    { isAbsolute: () => true, toNamespacedPath: (p) => p },
    { showMessageBox: async () => ({ response: 0 }) },
    () => ({}),
    async (frame) => { localAttested++; return { id: frame.id, cmd: 'provenance_execute', args: { cmd: frame.cmd } }; },
    { send: (senderId, hostId, gen, line) => forwarded.push({ senderId, hostId, gen, frame: JSON.parse(line) }) },
  );

  const send = async (hostId, frame) => {
    const event = {
      sender: {
        id: 42,
        isDestroyed: () => false,
        send: (channel, h, g, line) => replies.push({ channel, hostId: h, gen: g, frame: JSON.parse(line) }),
      },
    };
    await handler(event, hostId, 1, JSON.stringify(frame));
  };

  // Desktop saved paired-Full host forwards allowlisted Alfred/project-memory commands unchanged.
  for (const [i, cmd] of ['personal_send', 'personal_machine_link', 'personal_machine_claim', 'project_memory_save', 'project_memory_stage', 'project_memory_promote'].entries()) {
    await send('h-full', { id: i + 1, cmd, args: { assistantId: 'asst-1' } });
  }
  assert.deepEqual(forwarded.map((x) => [x.hostId, x.frame.cmd]), [
    ['h-full', 'personal_send'],
    ['h-full', 'personal_machine_link'],
    ['h-full', 'personal_machine_claim'],
    ['h-full', 'project_memory_save'],
    ['h-full', 'project_memory_stage'],
    ['h-full', 'project_memory_promote'],
  ]);
  assert.equal(replies.length, 0);
  assert.equal(localAttested, 0);

  // Paired non-Full, SSH, and unknown hosts stay refused even if the window's frame tries to spoof transport/tier.
  forwarded.length = 0;
  for (const [hostId, expectedErr] of [
    ['h-chat', mod.ALFRED_NEEDS_FULL_ACCESS],
    ['h-ro', mod.ALFRED_NEEDS_FULL_ACCESS],
    ['h-notier', mod.ALFRED_NEEDS_FULL_ACCESS],
    ['h-unknown', mod.ALFRED_NEEDS_FULL_ACCESS],
    ['h-ssh', mod.ALFRED_NEEDS_PAIRING],
    ['h-missing', mod.ALFRED_NEEDS_PAIRING],
  ]) {
    replies.length = 0;
    await send(hostId, {
      id: 10,
      cmd: 'personal_send',
      transport: 'paired',
      tier: 'full',
      host: { transport: 'paired', tier: 'full' },
      args: { assistantId: 'asst-1', transport: 'paired', tier: 'full' },
    });
    assert.equal(forwarded.length, 0, `${hostId} must not forward personal_send`);
    assert.equal(replies.length, 1, `${hostId} must reply with refusal`);
    assert.equal(replies[0].frame.err, expectedErr, `${hostId} refusal text`);
  }

  // Left-out personal_* commands stay refused on both paired Full and SSH without suggesting pairing.
  for (const cmd of [
    'personal_admin_trust_set',
    'personal_admin_execute',
    'personal_admin_undo',
    'personal_ship',
    'personal_sendblue_configure',
    'personal_sendblue_test',
    'personal_sendblue_disconnect',
    'personal_machine_allow',
    'personal_remote_projects_set',
    'personal_machine_disallow',
  ]) {
    assert.equal(mod.protectedCommands.has(cmd), true, `${cmd} must be protected`);
    assert.equal(mod.pairedFullRemoteCommands.has(cmd), false, `${cmd} must never be in pairedFullRemoteCommands`);
    for (const hostId of ['h-full', 'h-ssh']) {
      replies.length = 0;
      await send(hostId, { id: 15, cmd, args: {} });
      assert.equal(forwarded.length, 0, `${cmd} must not forward to ${hostId}`);
      assert.equal(replies.length, 1);
      assert.equal(replies[0].frame.err, mod.REMOTE_PROTECTED_REFUSAL, `${cmd} on ${hostId}`);
      assert.doesNotMatch(replies[0].frame.err, /pair this machine/i);
    }
  }
  assert.equal(mod.pairedFullRemoteCommands.has('personal_link_key'), false, 'personal_link_key must never be in pairedFullRemoteCommands');
  // Guard (Fix 0b): break by adding 'personal_machine_sync' back to protectedCommands in desktop/provenance.mjs.
  assert.equal(mod.protectedCommands.has('personal_machine_sync'), false, 'personal_machine_sync must never be signable by desktop provenance');
  assert.equal(mod.needsAttestation('personal_machine_sync', false), false, 'personal_machine_sync must never enter desktop attestation');
  assert.equal(mod.pairedFullRemoteCommands.has('personal_machine_sync'), false, 'personal_machine_sync must never be in pairedFullRemoteCommands');

  // An invented protected personal_* command is refused on paired Full through daemon:send.
  mod.protectedCommands.add('personal_something_new');
  try {
    replies.length = 0;
    await send('h-full', { id: 16, cmd: 'personal_something_new', args: {} });
    assert.equal(forwarded.length, 0, 'personal_something_new must not forward to paired Full');
    assert.equal(replies.length, 1);
    assert.equal(replies[0].frame.err, mod.REMOTE_PROTECTED_REFUSAL);
  } finally {
    mod.protectedCommands.delete('personal_something_new');
  }

  // Other protected commands, print grants, and local app preferences stay refused even on paired Full.
  for (const [cmd, expectedPattern] of [
    ['assistant_message', new RegExp(mod.REMOTE_PROTECTED_REFUSAL.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))],
    ['computer_set_enabled', new RegExp(mod.REMOTE_PROTECTED_REFUSAL.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))],
    ['project_task_lifecycle', new RegExp(mod.REMOTE_PROTECTED_REFUSAL.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))],
    ['legacy_import_apply', new RegExp(mod.REMOTE_PROTECTED_REFUSAL.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))],
    ['print_grant_create', /Print grants are managed on the local computer/],
    ['print_grant_list', /Print grants are managed on the local computer/],
    ['session_save', /App preferences are owned by/],
    ['settings_save', /App preferences are owned by/],
  ]) {
    replies.length = 0;
    await send('h-full', { id: 20, cmd, args: {} });
    assert.equal(forwarded.length, 0, `${cmd} must not forward to paired Full`);
    assert.equal(replies.length, 1);
    assert.match(replies[0].frame.err, expectedPattern, `${cmd} refusal`);
  }

  // Local host still uses local attestation for personal_send.
  replies.length = 0;
  await send('local', { id: 30, cmd: 'personal_send', args: { assistantId: 'asst-1', requestId: 'r1', text: 'hi' } });
  assert.equal(localAttested, 1);
  assert.equal(forwarded.length, 1);
  assert.equal(forwarded[0].hostId, 'local');
  assert.equal(forwarded[0].frame.cmd, 'provenance_execute');
});
