import test from'node:test';import assert from'node:assert/strict';import fs from'node:fs';import os from'node:os';import path from'node:path';import electron from'electron';import{createServer}from'vite';import{runElectronScenario}from'./helpers/electron-test.mjs';
test('actual assistant bridge survives view close/replacement, transfers to main chat, and explicit End stays ended',{timeout:120000},async()=>{
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'assistant-call-lifetime-'));
 const html=`<div id="root"></div><script type="module">
 import React,{useState}from'react';import{createRoot}from'react-dom/client';import{assistantVoiceKeeperOwner}from'/src/voice/assistantVoiceOwner.ts';import{AssistantVoiceKeeper}from'/src/voice/AssistantVoiceKeeper.tsx';import{useAssistantVoice}from'/src/voice/useAssistantVoice.ts';import{voiceController,voiceRegistration}from'/src/voice/coordinator.ts';
 const refs={a:{hostId:'mac-a',assistantId:'a'},b:{hostId:'mac-b',assistantId:'b'}};let voice={status:'listening',muted:false,voices:[],scope:{hostId:'mac-a',roomId:'assistant:a',participantId:'a'}};const subscribers=new Set();window.ends=[];voiceController.getState=()=>voice;voiceController.subscribe=fn=>(subscribers.add(fn),()=>subscribers.delete(fn));voiceController.end=async reason=>{window.ends.push(reason);voice={...voice,status:'off',scope:undefined};subscribers.forEach(fn=>fn())};
 const lanes=Object.fromEntries(Object.entries(refs).map(([key,ref])=>[key,{ref,name:key,offline:false,assistant:{id:ref.assistantId,hostId:ref.hostId,profile:{},messages:[],events:[]},sendRequest:()=>new Promise(resolve=>{window.accept=()=>resolve({eventId:'pe-1'})}),cancelReply:async(event,request)=>window.stops.push({key,event,request})}]));const backend={call:async()=>lanes.a.assistant};let saved;
 function Main({id}){useAssistantVoice({lane:lanes[id],backend});return React.createElement('div',{'data-main':id})}
 function Fixture(){const[mode,setMode]=useState({floating:'a',selected:null,archived:false});window.change=patch=>setMode(old=>({...old,...patch}));const available=Object.entries(refs).filter(([id])=>!(mode.archived&&id==='a')).map(([,ref])=>({ref}));const owner=assistantVoiceKeeperOwner({voice,available,selected:refs[mode.selected],floating:refs[mode.floating]});const id=owner?.assistantId;return React.createElement(React.Fragment,null,id&&React.createElement('div',{'data-keeper':id},React.createElement(AssistantVoiceKeeper,{key:JSON.stringify(owner),lane:lanes[id],backend})),mode.selected&&React.createElement(Main,{key:mode.selected,id:mode.selected}))}
 window.registration=()=>{try{return voiceRegistration({hostId:'mac-a',roomId:'assistant:a'}).bridge('a')}catch{return null}};window.remember=()=>saved=window.registration();window.same=()=>saved===window.registration();window.end=()=>voiceController.end('ended by user');window.callState=()=>voice.status;
 const root=createRoot(document.getElementById('root'));root.render(React.createElement(Fixture));
 window.select=(id,voiceEpoch=0)=>{lanes[id]={...lanes[id],voiceEpoch};root.render(React.createElement(Main,{id}))};
 window.stops=[];
 window.startStop=()=>{
  const bridge=window.registration();
  const turn={scope:{hostId:'mac-a',roomId:'assistant:a',participantId:'a'},requestId:'pending',text:'Sample'};
  window.pending=Promise.all([bridge.submit(turn),bridge.cancel(turn.requestId)]);
 };
 window.finishStop=async()=>{window.accept();await window.pending;return window.stops};
 </script>`;
 const server=await createServer({cacheDir:path.join(temp,'vite-cache'),server:{port:0},logLevel:'error',plugins:[{name:'assistant-lifetime',configureServer(s){s.middlewares.use('/__assistant_lifetime',async(_q,res)=>{res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__assistant_lifetime',html))})}}]});await server.listen();
 const main=path.join(temp,'main.cjs');fs.writeFileSync(main,`const{app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');app.whenReady().then(async()=>{const win=new BrowserWindow({show:false,webPreferences:{offscreen:true}}),run=s=>win.webContents.executeJavaScript(s),frame=()=>run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))'),wait=ms=>new Promise(r=>setTimeout(r,ms));try{await win.loadURL('http://localhost:${server.httpServer.address().port}/__assistant_lifetime');let ready=false;for(let i=0;i<600;i++){if(await run('!!window.registration&&!!registration()')){ready=true;break}await wait(25)}assert.ok(ready,'actual useAssistantVoice bridge registers');await run('remember();change({floating:null})');await frame();await wait(3200);assert.equal(await run('same()'),true,'OS close removes view, not live voice bridge');assert.deepEqual(await run('ends'),[]);await run('change({floating:"b",selected:"b"})');await frame();assert.equal(await run('document.querySelector("[data-keeper]").dataset.keeper'),'a','replacing float and selecting another assistant keep exact owner');assert.equal(await run('same()'),true);await run('change({selected:"a"})');await frame();assert.equal(await run('document.querySelectorAll("[data-keeper]").length'),0,'main chat owns registration without duplicate keeper');await wait(3200);assert.equal(await run('!!registration()'),true);assert.deepEqual(await run('ends'),[],'handoff survives unregister grace');await run('change({selected:null,floating:null})');await frame();await wait(3200);assert.equal(await run('!!registration()'),true,'leaving main view retains live owner');await run('end();change({floating:null})');await frame();await wait(3200);assert.equal(await run('callState()'),'off');assert.deepEqual(await run('ends'),['ended by user'],'closed views never revive an explicitly ended call');assert.equal(await run('document.querySelectorAll("[data-keeper]").length'),0);
 await run('select("a")');await frame();assert.ok(await run('!!registration()'));
 await run('remember();select("a")');await frame();assert.equal(await run('same()'),true);
 await run('select("a",1)');await frame();assert.ok(await run('!!registration()'));
 assert.equal(await run('same()'),false,'an ownership change needs a fresh bridge');
 await frame();await wait(3200);
 assert.ok(await run('!!registration()'),'the replacement is still registered after the handoff grace');
 assert.equal(await run('same()'),false);
 await run('startStop();select("b")');await frame();
 assert.equal(await run('document.querySelector("[data-main]").dataset.main'),'b');
 assert.deepEqual(await run('finishStop()'),[{key:'a',event:'pe-1',request:'voice:pending'}],'a stop awaiting receipt stays with its original owner and request');
 app.exit(0)}catch(e){console.error(e.stack);app.exit(1)}});`);
 try{const result=await runElectronScenario(electron,main,temp,{timeoutMs:60000,attempts:1});assert.equal(result.code,0,result.output)}finally{await server.close();fs.rmSync(temp,{recursive:true,force:true})}
});
