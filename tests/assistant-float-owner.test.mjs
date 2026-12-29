import { draftTurn, editDraft, draftProblem } from '../src/alfred/draftTurn.ts';
import test from'node:test';import assert from'node:assert/strict';import fs from'node:fs';import{transform}from'sucrase';import{assistantFloatState,validFloatAction,assistantCallCandidate}from'../src/assistantFloat.ts';import{assistantIdentityKey,assistantAppearance}from'../src/assistantIdentity.ts';
const source=fs.readFileSync(new URL('../src/useAssistantFloat.ts',import.meta.url),'utf8').replace(/^import .*;\n/gm,'').replace(/^export /gm,'');const compiled=transform(source,{transforms:['typescript']}).code;
import {assistantComposerDraftFor,setAssistantComposerField} from '../src/assistantComposerDrafts.ts';
function owner(savedPin=false){let cursor=0;const draftKey=crypto.randomUUID(),record=assistantComposerDraftFor(draftKey);const slots=[],effects=[],actions=[],calls=[];let action,closed;const setters=[],pinCalls=[],updates=[];let nativePin=savedPin;const bridge={alwaysOnTop:async(token,on)=>{pinCalls.push([token,on]);if(on!==undefined)nativePin=on;return nativePin},onAction:fn=>(action=fn,()=>{}),onClosed:fn=>(closed=fn,()=>{}),update:async(_token,patch)=>updates.push(patch),assistantVisibility:async(...a)=>calls.push(['visibility',...a]),assistantLayout:async(...a)=>calls.push(['layout',...a]),close:async()=>calls.push(['close'])};const voiceController={getState:()=>({status:'listening',muted:false,scope:{hostId:'local',roomId:'assistant:a'}}),subscribe:()=>()=>{},start:async()=>calls.push(['voice-start']),mute:()=>calls.push(['voice-mute']),end:async()=>calls.push(['voice-end'])};const ReactHooks={useState:initial=>{const i=cursor++;if(!(i in slots))slots[i]=initial;return[slots[i],value=>slots[i]=typeof value==='function'?value(slots[i]):value]},useRef:initial=>{const i=cursor++;return slots[i]??=( {current:initial})},useEffect:fn=>effects.push(fn),useCallback:fn=>fn,useSyncExternalStore:(_s,get)=>get()};const hook=new Function(...Object.keys(ReactHooks),'window','draftTurn','editDraft','draftProblem','assistantIdentityKey','assistantAppearance','assistantFloatState','validFloatAction','assistantCallCandidate','assistantComposerDraftFor','setAssistantComposerField','voiceController','createAssistantAvatarApi',compiled+';return useAssistantFloat;')(...Object.values(ReactHooks),{apexDeck:{popout:bridge}},draftTurn,editDraft,draftProblem,assistantIdentityKey,assistantAppearance,assistantFloatState,validFloatAction,assistantCallCandidate,assistantComposerDraftFor,setAssistantComposerField,voiceController,()=>undefined);const ref={hostId:'local',assistantId:'a'},float={token:'owner-token',ref},lane={name:'Alfred',draftKey,ref,offline:false,assistant:{id:'a',messages:[]},send:async()=>calls.push(['send'])};const props={float,setFloat:v=>setters.push(v),lane,appearance:{},threadContext:{threads:[{id:'allowed',title:'Allowed'}],followedThreadIds:[],activeThreadId:null,canCreateThread:true},onDetails(){},onFollowThreads:ids=>actions.push(['follow',ids]),onActiveThread:id=>actions.push(['active',id]),onNewThread:async()=>actions.push(['new'])};const render=()=>{cursor=0;effects.length=0;return hook(props)};render();for(const effect of [...effects])effect();return{props,record,send:(a,token='owner-token')=>action(token,a),closed:()=>closed('owner-token'),render,calls,actions,setters,pinCalls,updates,publish:()=>{render();for(const effect of [...effects])effect()}}}
test('a float submits through the owner outbox and keeps edits across late receipts',async()=>{
  const o=owner();
  const saved=Promise.withResolvers();
  const lane=o.props.lane;
  lane.offline=true;
  lane.queueMessage=(text,design,shares,requestId)=>{o.calls.push([text,design,shares,requestId]);return saved.promise};
  lane.delivery={pending:[{state:'queued',text:'Pending',id:'first'}]};
  o.publish();
  assert.equal(o.updates.at(-1).float.canQueue,true);
  assert.equal(o.updates.at(-1).float.pendingLabel,'Queued on this device');
  const draft=text=>o.send({type:'assistant-draft',text});
  const send=(text,requestId)=>o.send({type:'assistant-send',text,requestId,replyVersion:o.updates.at(-1).float.replyVersion});
  draft('Once');
  send('Once','mac:float-1');
  assert.deepEqual(o.calls,[['Once',undefined,undefined,'mac:float-1']]);
  draft('Keep this edit');
  saved.resolve();
  await new Promise(resolve=>setImmediate(resolve));
  o.publish();
  assert.deepEqual(o.updates.at(-1).float.receipt,{requestId:'mac:float-1',saved:true});
  assert.equal(o.record.fields.get('text'),'Keep this edit');
  lane.queueMessage=async()=>{throw Error('Storage unavailable')};
  send('Keep this edit','mac:float-2');
  await new Promise(resolve=>setImmediate(resolve));
  o.publish();
  assert.equal(o.record.fields.get('text'),'Keep this edit');
  assert.deepEqual(o.updates.at(-1).float.receipt,{requestId:'mac:float-2',saved:false});
  assert.match(o.updates.at(-1).float.error,/Storage unavailable/);
  lane.queueMessage=async()=>{};
  send('Keep this edit','mac:float-3');
  await new Promise(resolve=>setImmediate(resolve));
  o.publish();
  assert.equal(o.record.fields.get('text'),'');
  const late=Promise.withResolvers();
  lane.queueMessage=()=>late.promise;
  draft('Again');
  send('Again','mac:float-4');
  draft('');
  draft('Again');
  late.resolve();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(o.record.fields.get('text'),'Again','retyping the same text is a new edit');
  o.props.lane=null;
  o.publish();
  assert.equal(o.updates.at(-1).float.offline,true);
  assert.ok(!o.updates.at(-1).float.canQueue);
  assert.equal(o.updates.at(-1).float.lines.length,0);
  assert.equal(o.updates.at(-1).float.call.muted,false);
  send('Unavailable','mac:float-5');
  o.publish();
  assert.deepEqual(o.updates.at(-1).float.receipt,{requestId:'mac:float-5',saved:false});
  o.send({type:'assistant-end'});
  assert.deepEqual(o.calls.at(-1),['voice-end']);
});

test('Hide retains owner/lane and active voice rather than closing the float',()=>{const o=owner();o.send({type:'assistant-hide'});assert.equal(o.render().visible,false);assert.deepEqual(o.calls,[['visibility','owner-token',false]]);assert.deepEqual(o.setters,[]);assert.ok(!o.calls.some(c=>c[0]==='voice-end'||c[0]==='close'))});
test('only eligible IDs and this float token can alter parent thread context',()=>{const o=owner();o.send({type:'assistant-follow',threadIds:['forbidden']});o.send({type:'assistant-active-thread',threadId:'forbidden'});o.send({type:'assistant-active-thread',threadId:'allowed'},'another-token');assert.deepEqual(o.actions,[]);o.send({type:'assistant-follow',threadIds:['allowed']});o.send({type:'assistant-active-thread',threadId:'allowed'});o.send({type:'assistant-active-thread',threadId:null});assert.deepEqual(o.actions,[['follow',['allowed']],['active','allowed'],['active',null]])});

test('Keep on top reads saved preference and only its owner can change the native setting',async()=>{const o=owner(true);await Promise.resolve();o.publish();assert.equal(o.updates.at(-1).float.alwaysOnTop,true);assert.deepEqual(o.pinCalls,[['owner-token',undefined],['owner-token',undefined]]);o.send({type:'assistant-pin',on:false},'another-token');o.send({type:'assistant-pin',on:'false'});assert.equal(o.pinCalls.length,2);o.send({type:'assistant-pin',on:false});await Promise.resolve();assert.deepEqual(o.pinCalls,[['owner-token',undefined],['owner-token',undefined],['owner-token',false]]);o.send({type:'assistant-pin',on:true});await Promise.resolve();assert.deepEqual(o.pinCalls.at(-1),['owner-token',true]);});

test('native pin bridge rejects unrelated owners and preserves read-only saved-state queries',async()=>{const native=fs.readFileSync(new URL('../desktop/main.mjs',import.meta.url),'utf8');const body=native.split("handle('popout:always-on-top', async (entry, token, on) => {")[1].split('\n});')[0];let pinned=true;const changes=[];const target={token:'saved-token',floatId:'assistant-a',ownerId:10,win:{id:20,isDestroyed:()=>false,setAlwaysOnTop:(on,level)=>{pinned=on;changes.push([on,level])},isAlwaysOnTop:()=>pinned}};const handler=new Function('validToken','popoutWindows','return async(entry,token,on)=>{'+body+'}')(token=>token==='saved-token',new Map([[20,target]]));assert.equal(await handler({win:{id:10}},'saved-token'),true);assert.deepEqual(changes,[]);assert.equal(await handler({win:{id:99}},'saved-token',false),false);assert.equal(pinned,true);assert.equal(await handler({win:{id:10}},'saved-token',false),false);assert.deepEqual(changes,[[false,'floating']]);assert.equal(await handler(target,'saved-token',true),true);assert.equal(await handler({win:{id:10}},'wrong-token',false),false);assert.equal(pinned,true)});

test('the popout only answers the question it showed, across intervening host and project updates',async()=>{
  const o=owner();
  const {lane}=o.props;
  const record=lane.assistant;
  lane.canAnswerWork=true;
  record.counters={message:1,event:1};
  record.messages=[{id:'m',role:'system',kind:'approval',at:3,text:'internal'}];
  lane.workQuestion={messageId:'m',text:'May I read “a.txt”?',replaces:[]};
  record.remoteProjects={grants:[],jobs:[]};
  record.chatReplyTarget={revision:1};
  const state=()=>o.updates.at(-1).float;
  o.publish();
  assert.equal(state().lines.at(-1).text,lane.workQuestion.text);
  assert.equal(state().lines.at(-1).literal,true);
  const answer=replyVersion=>o.send({type:'assistant-send',text:'yes',requestId:'request',replyVersion});
  for(const change of [
    ()=>lane.workQuestion.text='May I read “b.txt”?',
    ()=>record.counters.message++,
    ()=>record.counters.event++,
    ()=>record.chatReplyTarget.revision++,
    ()=>record.chatCancelTarget={revision:1},
    ()=>record.remoteProjects.grants.push({id:'g'}),
    ()=>record.remoteProjects.jobs.push({id:'j',revision:1}),
    ()=>record.remoteProjects.jobs[0].revision++,
  ]){
    const shown=state().replyVersion;
    change();o.publish();
    assert.notEqual(state().replyVersion,shown);
    answer(shown);await new Promise(resolve=>setImmediate(resolve));o.publish();
    assert.equal(state().receipt.saved,false);
    assert.match(state().error,/conversation changed/);
  }
  assert.deepEqual(o.calls,[]);
  record.conversationFrom=3;
  o.publish();answer(state().replyVersion);await new Promise(resolve=>setImmediate(resolve));o.publish();
  assert.match(state().error,/What needs approval/);
  assert.deepEqual(o.calls,[]);
  record.conversationFrom=0;
  o.publish();
  const current=state().replyVersion;
  record.messages[0].reactions=[{emoji:'ok'}];
  o.publish();
  assert.equal(state().replyVersion,current);
  o.send({type:'assistant-draft',text:'yes',replyVersion:current});
  answer(current);
  assert.deepEqual(o.calls,[['send']]);
});

test('the popout binds the first edit even when Submit sees a different live prompt',async()=>{
  const o=owner();
  const {lane}=o.props;
  lane.canAnswerWork=true;
  lane.assistant.messages=[{id:'first',kind:'approval',role:'system',at:1,text:'internal'}];
  lane.workQuestion={messageId:'first',text:'Read A?',replaces:[]};
  o.publish();
  const version=()=>o.updates.at(-1).float.replyVersion;
  const edit=text=>o.send({type:'assistant-draft',text,replyVersion:version()});
  edit('y');
  lane.workQuestion={messageId:'second',text:'Read B?',replaces:[]};
  lane.assistant.messages=[{id:'second',kind:'approval',role:'system',at:2,text:'internal'}];
  o.publish();edit('yes');
  o.send({type:'assistant-send',requestId:'first',text:'yes',replyVersion:version()});
  await new Promise(resolve=>setImmediate(resolve));o.publish();
  assert.deepEqual(o.calls,[]);
  assert.match(o.updates.at(-1).float.error,/clear and retype/);
  edit('');edit('yes');
  o.send({type:'assistant-send',requestId:'second',text:'yes',replyVersion:version()});
  assert.deepEqual(o.calls,[['send']]);
});

test('an unconfirmed popout send reuses exactly its in-flight or saved receipt after counters advance',async()=>{
  const o=owner();
  const {lane}=o.props;
  const held=Promise.withResolvers();
  const calls=[];
  lane.assistant.counters={event:1,message:1};
  lane.queueMessage=async(text,_design,_shares,requestId)=>{calls.push([requestId,text]);await held.promise};
  o.publish();
  const patch=()=>o.updates.at(-1).float;
  const replyVersion=patch().replyVersion;
  const send={type:'assistant-send',requestId:'same-attempt',text:'Hello',replyVersion};
  o.send({type:'assistant-draft',text:'Hello',replyVersion});
  o.send(send);o.send(send);
  assert.deepEqual(calls,[['same-attempt','Hello']]);
  lane.assistant.counters.event++;
  held.resolve();
  const flush=async()=>{await new Promise(resolve=>setImmediate(resolve));o.publish()};
  await flush();
  assert.equal(patch().receipt.saved,true);
  const previous=o.updates.length;
  o.send(send);await flush();
  assert.ok(o.updates.length>previous,'the exact stored receipt is published again');
  assert.equal(patch().receipt.saved,true);
  o.send({type:'assistant-draft',text:'Hello',replyVersion:patch().replyVersion});
  o.send(send);await flush();
  assert.equal(o.record.fields.get('text'),'Hello','the original receipt cannot erase a newer edit');
  o.send({...send,text:'Something else'});await flush();
  assert.equal(patch().receipt.saved,false);
  o.send({...send,replyVersion:patch().replyVersion});await flush();
  assert.equal(patch().receipt.saved,false);
  lane.routeHostId='different';o.publish();o.send(send);await flush();
  assert.equal(patch().receipt.saved,false);
  assert.equal(calls.length,1);
});

test('after a lost response, an exact recorded request can confirm an old answer but cannot authorize a new question',async()=>{
  const o=owner();
  const {lane}=o.props;
  let calls=0;
  lane.assistant.counters={event:1,message:1};
  lane.assistant.messages=[{id:'m',kind:'approval',role:'system',at:1,text:'internal'}];
  lane.workQuestion={messageId:'m',text:'Read A?',replaces:[]};
  lane.canAnswerWork=true;
  lane.send=async()=>{calls++;throw new Error('Lost response')};
  o.publish();
  const state=()=>o.updates.at(-1).float;
  const replyVersion=state().replyVersion;
  const send={type:'assistant-send',requestId:'original',text:'yes',replyVersion};
  o.send({type:'assistant-draft',text:'yes',replyVersion});
  const retry=async()=>{o.send(send);await new Promise(resolve=>setImmediate(resolve));o.publish();return state().receipt.saved};
  assert.equal(await retry(),false);
  lane.workQuestion.text='Read B?';lane.assistant.counters.event++;
  lane.assistant.events=[{id:'new',requestId:'original',source:{kind:'human',text:'no'}}];
  o.publish();
  assert.equal(await retry(),false);
  assert.equal(o.record.fields.get('text'),'yes');
  lane.assistant.events[0].source.text='yes';
  o.publish();
  assert.equal(await retry(),true);
  assert.equal(o.record.fields.get('text'),'');
  assert.equal(calls,1);
});
