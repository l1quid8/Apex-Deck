import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const page = `<meta name="viewport" content="width=device-width,initial-scale=1"><div id="root"></div>
<script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { PhoneApp } from '/src/phone/PhoneApp.tsx';
  import { machinesKey } from '/src/phoneRules.ts';
  import '/src/styles.css';
  import '/src/thinkingGlyph.css';
  import '/src/phone/phone.css';
  const monitor = location.search.includes('monitor');
  const server = location.search.includes('server');
  const kick = new URLSearchParams(location.search).get('kick');
  const profile = (id, display_name) => ({id, display_name, persona:'', access:'read', effort:null, backend:{kind:'scripted',lines:['ok']}});
  const bots = [profile('one','Quartz'), profile('two','Cedar'), profile('new','Ash')];
  const workspace = {id:'project',name:'Lab',path:'/project'};
  const session = {version:1,workspaces:[workspace,{id:'old',name:'copy',family:'copy',path:'/work/copy',hostProjectRevision:1}],
    panes:[{id:'room',workspaceId:'old',kind:'chat',title:'Old name',closed:true}],profiles:bots,section:'threads'};
  const owner = {workspaceId:'project',cwd:workspace.path,hostId:'local',conversationId:'monitor'};
  const item = {id:'room',kind:'work',title:'Study the sample',titleExplicit:true,metadataRevision:1,cwd:'/work/copy',
    projectCwd:workspace.path,folderName:workspace.name,assistantTaskId:'t',assistantTaskMode:'isolated',
    assistantTaskWorkers:['one','two'],assistantTaskAttempts:1, assistantTaskStatus:'running',updatedAt:Date.now()};
  const participants = bots.slice(0,2);
  const alfred = {id:'a',hostId:'host',name:'Alfred',revision:1,allowedFolders:[],projects:[],tasks:[],
    delegatedWork:[{taskId:'t',sourceEventId:'event',revision:1,executionThreadId:'room',status:'running',canStop:true,canRemove:false,deleted:false}],
    messages:[{id:'source',kind:'chat',role:'human',text:'Study the sample',eventId:'event',at:1},
      {id:'announcement',role:'assistant',kind:'chat',text:'Quartz is working on it.',taskId:'t',eventId:'event',at:2}]};
  let active = ['one','two'], seq = 0;
  if(kick){
    active=[];
    Object.assign(item,{assistantTaskStatus:'done',assistantTaskCanRemoveOriginal:true,
      assistantTaskMode:'read_only',assistantTaskLinked:kick==='linked'});
    participants.push({...bots[2],access:'full'});
  }
  window.calls = [];
  window.WebSocket = class {
    listeners = {};
    constructor(){setTimeout(()=>this.emit('open',{}),0)}
    addEventListener(name,fn){(this.listeners[name]??=[]).push(fn)}
    emit(name,data){for(const fn of this.listeners[name]??[]) fn(data)}
    close(){this.emit('close',{})}
    receive(frame){this.emit('message',{data:JSON.stringify(frame)})}
    send(line) {
      const {cmd,id,args}=JSON.parse(line);
      let ok=null;
      const acted = ['room_set_trashed','room_delete','room_close','room_create','room_add_participant','room_remove_participant','room_dismiss_agent_copy','room_stop'];
      if(acted.includes(cmd)) window.calls.push([cmd,args]);
      switch(cmd) {
        case 'hello':ok={protocol:1,host_id:'host',boot_id:'b',last_seq:0,resumed:false,access:{tier:kick==='limited'?'chat':'full'},capabilities:['assistant_delegation','room_trash_v1','chat_rooms',...(kick==='older'?[]:['alfred_worker_threads_v1'])]};break;
        case 'session_load':ok=server?null:session;break;
        case 'personal_list':ok=[alfred];break;
        case 'chat_list':ok={rooms:[item],projects:[{path:'/project',name:'Lab',revision:1,removed:false}]};break;
        case 'monitor_get':ok=monitor && args.workspaceId==='project'?owner:null;break;
        case 'assistant_tasks_list': {
          window.sawMonitor=true;
          const task={id:'t',workspaceId:'project',owner,executionThreadId:'room',mode:'isolated',status:item.assistantTaskStatus,
            destination:{newThread:true},originalRequest:item.title,revision:seq+1,updatedAtMs:1,lineage:{project:{...owner,hostId:'host'},assistant:{hostId:'host',assistantId:'a'}},workers:item.assistantTaskWorkers,attempts:[{runId:'run'}]};
          ok={workspaceId:'project',revision:seq+1,tasks:[task],executions:[{taskId:'t',threadId:'room',workspaceId:'project',mode:'isolated',
            pane:{id:'room',kind:'chat',workspaceId:'project',hostId:'local',started:true,options:{},title:item.title,participants,executionPath:item.cwd,assistantTaskId:'t'}}]};
          break;
        }
        case 'room_state':ok={assistantTaskId:'t',active,approvals:[],questions:[],cwd:item.cwd,
          snapshot:{kind:'work',participants,options:{policy:'mention',max_bot_hops:0},transcript:[],pins:[],usage:{},changes:[]}};break;
        case 'room_stop': {
          const stopped=active.filter(who=>!args.participant||args.participant===who);
          active=active.filter(who=>!stopped.includes(who));
          if(!active.length){
            item.assistantTaskStatus=monitor?'cancelled':'interrupted';
            if(monitor)item.assistantTaskCanRemoveOriginal=true;
          }
          for(const who of stopped)this.receive({seq:++seq,event:'room-event',payload:{room:'room',event:{type:'participant_idle',id:who}}});
          this.receive({seq:++seq,event:'assistant-tasks-changed',payload:{workspaceId:'project'}});
          break;
        }
        case 'room_add_participant': participants.push(args.participant);break;
        case 'room_remove_participant': participants.splice(participants.findIndex(p=>p.id===args.participant),1);break;
        case 'room_set_trashed':item.trashedAt=args.trashed?Date.now():null;ok={trashedAt:item.trashedAt};break;
        case 'room_targets':case 'library_list':case 'monitor_list':case 'agents_detect':case 'agent_models':case 'room_bot_models':ok=[];break;
      }
      setTimeout(()=>this.receive({id,ok}),0);
    }
  };
  localStorage.clear();
  localStorage.setItem(machinesKey(),JSON.stringify([{id:server?'qa-server':'local',name:'Test computer',kind:server?'server':'mac',url:'ws://fixture',token:'fixture'}]));
  if (!server) localStorage.setItem('apex-deck.phone.session.v1',JSON.stringify(session));
  createRoot(document.getElementById('root')).render(React.createElement(PhoneApp));
</script>`;

const desktop = `<div id="root"></div><script type="module">
  import React from "react";
  import {createRoot} from "react-dom/client";
  import {ChatPane} from "/src/ChatPane.tsx";
  import {getBackend} from "/src/backend.ts";
  import "/src/styles.css";
  import "/src/thinkingGlyph.css";
  const profile = (id,display_name) => ({id,display_name,persona:'',access:'full',effort:null,backend:{kind:'scripted',lines:['ok']}});
  const pane = {id:'room',kind:'chat',workspaceId:'ws',title:'Study',assistantTaskId:'t',assistantTaskMode:'read_only',assistantTaskWorkers:['one','two']};
  const participants = [profile('one','Quartz'),profile('two','Cedar')];
  const settled = location.search.includes('settled');
  if(settled) Object.assign(pane,{assistantTaskStatus:'done',assistantTaskCanRemoveOriginal:true});
  window.calls = [];
  const backend = {...await getBackend(),supports:cap=>cap==='alfred_worker_threads_v1',
    roomCreate:async()=>{throw Error('Must attach');},roomClose:async()=>{},roomSteps:async()=>null,
    roomState:async()=>({recovery_seq:1,assistantTaskId:'t',active:settled?[]:['one','two'],approvals:[],snapshot:{participants,options:{policy:'mention',max_bot_hops:3},transcript:[]}}),
    roomStop:async(id,who)=>window.calls.push(['stop',id,who??null]),
    roomAddParticipant:async(id,p)=>window.calls.push(['add',id,p.id,p.access]),
    roomRemoveParticipant:async(id,who)=>window.calls.push(['remove',id,who]),
    onRoomEvent:async()=>()=>{},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{}};
  createRoot(document.getElementById('root')).render(React.createElement('div',{className:'pane-body',style:{height:'100vh'}},
    React.createElement(ChatPane,{pane,cwd:'/project',agents:[],backend,focused:true,onActivity(){},profiles:[...participants,profile('new','Ash')],
    onProfilesChange(){},disabledProviders:[],jobAttempt:1,jobReopenAfter:null})));
</script>`;

async function scenario(url) {
  const {app,BrowserWindow} = require('electron');
  const assert = require('node:assert/strict');
  await app.whenReady();
  const win = new BrowserWindow({show:false,width:390,height:845,webPreferences:{backgroundThrottling:false}});
  const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
  const wait = async fn => {
    for (let i=0; i<360; i++) { if (await run(fn)) return; await new Promise(resolve=>setTimeout(resolve,25)); }
    throw Error(String(fn)+' '+await run(()=>document.body.innerText.slice(0,1000)));
  };
  try {
    for (const monitor of [false,true]) {
      await win.loadURL(url + (monitor?'?monitor':''));
      await wait(()=>document.querySelector('.ph-tl-thread')?.innerText.includes('Study the sample'));
      if (monitor) await wait(()=>window.sawMonitor);
      assert.equal(await run(()=>document.querySelectorAll('.ph-tl-project .ph-tl-thread').length),1);
      assert.match(await run(()=>document.body.innerText),/Lab/);
      assert.doesNotMatch(await run(()=>document.body.innerText),/\bcopy\b/);
      await run(()=>document.querySelector('.ph-tl-thread').click());
      await wait(()=>!!document.querySelector('.ph-crew-add'));
      assert.ok(await run(()=>document.querySelector('.ph-chat-content').scrollHeight < innerHeight));
      await run(()=>document.querySelector('.ph-crew-add').click());
      await wait(()=>!!document.querySelector('[aria-label="Add Ash"]:not(:disabled)'));
      assert.ok(await run(()=>document.querySelector('[aria-label="Remove Quartz"]').disabled));
      await run(()=>document.querySelector('[aria-label="Add Ash"]').click());
      await wait(()=>!!document.querySelector('[aria-label="Remove Ash"]:not(:disabled)'));
      await run(()=>document.querySelector('[aria-label="Remove Ash"]').click());
      await wait(()=>!!document.querySelector('[aria-label="Add Ash"]:not(:disabled)'));
      await run(()=>document.querySelector('[aria-label="Close"]').click());
      const menu = async () => {
        await run(()=>document.querySelector('.ph-menu-btn').click());
        await wait(()=>!!Array.from(document.querySelectorAll('.ph-srow')).find(button=>button.innerText.includes('Move to Trash')));
      };
      await menu();
      assert.ok(await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Move to Trash')).disabled));
      await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Stop Quartz')).click());
      await wait(()=>window.calls.some(([cmd])=>cmd==='room_stop'));
      await menu();
      await wait(()=>Array.from(document.querySelectorAll('.ph-srow')).some(b=>b.innerText.includes('Stop Cedar')));
      await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Stop all')).click());
      await menu();
      await wait(()=>Array.from(document.querySelectorAll('.ph-srow:not(:disabled)')).some(b=>b.innerText.includes('Move to Trash')));
      if(monitor){
        await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Add or remove agents')).click());
        await wait(()=>!!document.querySelector('[aria-label="Remove Quartz"]:not(:disabled)'));
        await run(()=>{window.confirm=text=>{window.ask=text;return false};document.querySelector('[aria-label="Remove Quartz"]').click();});
        assert.match(await run(()=>window.ask),/can’t add Quartz back/);
        assert.equal(await run(()=>window.calls.length),4);
        await run(()=>{window.confirm=()=>true;document.querySelector('[aria-label="Remove Quartz"]').click();});
        await wait(()=>!!document.querySelector('[aria-label="Add Quartz"]:disabled'));
        await run(()=>document.querySelector('[aria-label="Remove Cedar"]').click());
        await wait(()=>!!document.querySelector('[aria-label="Add Cedar"]:disabled'));
        await run(()=>document.querySelector('[aria-label="Close"]').click());
        await wait(()=>!!document.querySelector('.ph-crew:not(.shut) .ph-crew-add'));
        await run(()=>document.querySelector('.ph-crew-add').click());
        await wait(()=>!!document.querySelector('[aria-label="Add Ash"]:not(:disabled)'));
        await run(()=>document.querySelector('[aria-label="Add Ash"]').click());
        await wait(()=>!!document.querySelector('[aria-label="Remove Ash"]:not(:disabled)'));
        await run(()=>document.querySelector('[aria-label="Close"]').click());
        await menu();
      }
      await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Move to Trash')).click());
      await wait(()=>!!document.querySelector('.ph-tl-archived'));
      assert.equal(await run(()=>document.querySelectorAll('.ph-tl-thread').length),0);
      await run(()=>document.querySelector('.ph-tl-archived').click());
      await wait(()=>Array.from(document.querySelectorAll('.ph-srow')).some(b=>b.innerText.includes('Restore Study')));
      await run(()=>Array.from(document.querySelectorAll('.ph-srow')).find(b=>b.innerText.includes('Restore Study')).click());
      await wait(()=>document.querySelector('.ph-tl-thread')?.innerText.includes('Study the sample'));
      assert.equal(await run(()=>!!document.querySelector('.ph-menu-btn')),false);
      assert.deepEqual(await run(()=>window.calls.map(([cmd,args])=>[cmd,args.id,typeof args.participant==='object'&&args.participant?args.participant.id:args.participant??args.trashed??null])),[
        ['room_add_participant','room','new'], ['room_remove_participant','room','new'],
        ['room_stop','room','one'], ['room_stop','room',null],
        ...(monitor?[['room_remove_participant','room','one'],['room_remove_participant','room','two'],['room_add_participant','room','new']]:[]),
        ['room_set_trashed','room',true], ['room_set_trashed','room',false],
      ]);
    }
    const agentCard = async () => {
      await run(()=>document.querySelector('.ph-crew-pill[aria-label^="Quartz"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true})));
      await wait(()=>[...document.querySelectorAll('.ph-sheet button')].some(b=>b.textContent==='Kick Quartz'));
    };
    for(const state of ['older','limited','linked','allowed']){
      await win.loadURL(url+'?kick='+state);
      await wait(()=>!!document.querySelector('.ph-tl-thread'));
      await run(()=>document.querySelector('.ph-tl-thread').click());
      await wait(()=>!!document.querySelector('.ph-crew-add'));
      await agentCard();
      if(state!=='allowed'){
        assert.ok(await run(()=>[...document.querySelectorAll('.ph-sheet button')].find(b=>b.textContent==='Kick Quartz').disabled));
        assert.deepEqual(await run(()=>window.calls),[]);
        continue;
      }
      const kickOriginal = () => run(()=>[...document.querySelectorAll('.ph-sheet button')].find(b=>b.textContent==='Kick Quartz').click());
      await run(()=>{window.confirm=text=>{window.ask=text;return false}});
      await kickOriginal();
      await wait(()=>!document.querySelector('.ph-sheet'));
      assert.match(await run(()=>window.ask),/can’t add Quartz back/);
      assert.deepEqual(await run(()=>window.calls),[]);
      await agentCard();
      await run(()=>{window.confirm=()=>true});
      await kickOriginal();
      await wait(()=>!document.querySelector('.ph-crew-pill[aria-label^="Quartz"]'));
      assert.equal(await run(()=>!!document.querySelector('.ph-undo')),false);
      await run(()=>document.querySelector('.ph-crew-pill[aria-label^="Ash"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true})));
      await wait(()=>[...document.querySelectorAll('.ph-sheet button')].some(b=>b.textContent==='Kick Ash'));
      await run(()=>[...document.querySelectorAll('.ph-sheet button')].find(b=>b.textContent==='Kick Ash').click());
      await wait(()=>!!document.querySelector('.ph-undo'));
      await run(()=>document.querySelector('.ph-undo button').click());
      await wait(()=>!!document.querySelector('.ph-crew-pill[aria-label^="Ash"]'));
      assert.deepEqual(await run(()=>window.calls.map(([cmd,args])=>[cmd,args.id,args.participant.id??args.participant,args.participant.access??null])),[
        ['room_remove_participant','room','one',null],['room_remove_participant','room','new',null],['room_add_participant','room','new','read'],
      ]);
    }
    await win.loadURL(url+'?server');
    await wait(()=>!!document.querySelector('.ph-tl-thread'));
    await run(()=>document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(()=>!!document.querySelector('[data-message-id="source"] .action-disclosure'));
    await run(()=>document.querySelector('[data-message-id="source"] .action-disclosure').click());
    await wait(()=>!!document.querySelector('.alfred-message-work button'));
    assert.equal(await run(()=>document.querySelector('.alfred-message-work button').innerText),'Open thread');
    await run(()=>document.querySelector('.alfred-message-work button').click());
    await wait(()=>!!document.querySelector('.ph-crew-add'));
    assert.equal(await run(()=>!!window.sawMonitor),false);
    assert.match(await run(()=>document.querySelector('.ph-nav-title').getAttribute('aria-label')),/Study the sample.*Lab/);
    await run(()=>document.querySelector('[aria-label="Back to Alfred"]').click());
    await wait(()=>!!document.querySelector('[data-message-id="source"] .action-disclosure'));
    assert.deepEqual(await run(()=>window.calls),[]);
    win.setSize(1200,760);
    await win.loadURL(url+'-desktop');
    await wait(()=>!!document.querySelector('button[aria-label="Stop Quartz"]:not(:disabled)'));
    await run(()=>document.querySelector('.chip-add[aria-label="Add agent"]').click());
    await wait(()=>!!document.querySelector('.quick-add-saved button'));
    await run(()=>document.querySelector('.quick-add-saved button').click());
    await wait(()=>!!document.querySelector('.quick-add button[type="submit"]:not(:disabled)'));
    await run(()=>document.querySelector('.quick-add button[type="submit"]').click());
    await wait(()=>!!document.querySelector('.chip-kick[aria-label="Kick Ash"]'));
    await run(()=>document.querySelector('.chip-kick[aria-label="Kick Ash"]').click());
    await wait(()=>window.calls.length===2);
    await run(()=>document.querySelector('button[aria-label="Stop Quartz"]').click());
    await wait(()=>window.calls.length===3);
    await run(()=>Array.from(document.querySelectorAll('button.chip-stop')).find(b=>b.innerText.includes('Stop all')).click());
    await wait(()=>window.calls.length===4);
    assert.deepEqual(await run(()=>window.calls),[
      ['add','room','new','read'],['remove','room','new'],['stop','room','one'],['stop','room',null],
    ]);
    await win.loadURL(url+'-desktop?settled');
    await wait(()=>!!document.querySelector('.chip-kick[aria-label="Kick Quartz"]:not(:disabled)'));
    await run(()=>{window.confirm=text=>{window.ask=text;return true};document.querySelector('.chip-kick[aria-label="Kick Quartz"]').click();});
    await wait(()=>!document.querySelector('.chip-kick[aria-label="Kick Quartz"]'));
    assert.match(await run(()=>window.ask),/can’t add Quartz back/);
    assert.deepEqual(await run(()=>window.calls),[['remove','room','one']]);
    assert.ok(await run(()=>![...document.querySelectorAll('button')].some(button=>button.innerText==='Undo')));
    await run(()=>document.querySelector('.chip-add[aria-label="Add agent"]').click());
    await wait(()=>!!document.querySelector('.quick-add-saved button'));
    assert.equal(await run(()=>document.querySelectorAll('.quick-add-saved button').length),1);
    assert.match(await run(()=>document.querySelector('.quick-add-saved').innerText),/Ash/);
    app.exit(0);
  } catch(error) {console.error(error);app.exit(1);}
}

test('desktop and phone worker threads support teammates and stop, with phone Trash and restore with or without a monitor', {timeout:120000}, async()=>{
  const temp=await mkdtemp(path.join(os.tmpdir(),'worker-phone-'));
  const server=await createServer({cacheDir:path.join(temp,'vite-cache'),server:{host:'127.0.0.1',port:0},logLevel:'error',
    plugins:[{name:'worker-thread',configureServer(server){
      for (const [route,html] of [['/__worker-desktop',desktop],['/__worker',page]]) server.middlewares.use(route,async(_req,res)=>{
        res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml(route,html));
      });
    }}]});
  try {
    await server.listen();
    const main=path.join(temp,'main.cjs');
    await writeFile(main,'('+scenario.toString()+')('+JSON.stringify('http://127.0.0.1:'+server.httpServer.address().port+'/__worker')+')');
    const result=await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  } finally {await server.close();await rm(temp,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
});
