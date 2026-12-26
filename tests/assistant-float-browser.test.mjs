import test from 'node:test';import assert from 'node:assert/strict';import fs from 'node:fs';import os from 'node:os';import path from 'node:path';import electron from 'electron';import {createServer}from'vite';import {runElectronScenario}from'./helpers/electron-test.mjs';
test('the floating assistant handles gestures, the picker and draft delivery across owner updates',{timeout:120000},async()=>{
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'deck-float-ui-'));
 const html=`<div id="root"></div><script type="module">
 import {BUILTIN_SKINS}from'/src/themes.ts';
 // Load the production entry after installing the isolated owner bridge, including every transitive stylesheet.
 const listeners=new Set();let state={name:'Alfred',ref:{hostId:'local',assistantId:'a'},look:{seed:'saved-avatar',color:'#ac8fe3'},offline:false,paused:false,lines:[{id:'m',role:'assistant',text:'A real **formatted** reply from the owner.',approval:false}],draft:'',error:'',call:{muted:false},alwaysOnTop:false,presentation:'pill',context:{threads:[{id:'one',title:'Appearance Studio',projectName:'Deck',status:'Working'},{id:'two',title:'Computer Use',status:'Waiting for you'},{id:'closed',title:'Release notes',closed:true}],followedThreadIds:['one','two'],activeThreadId:'one',canCreateThread:true}};
 window.setTheme=id=>listeners.forEach(fn=>fn({appearance:BUILTIN_SKINS.find(s=>s.id===id).appearance}));window.skinIds=BUILTIN_SKINS.map(s=>s.id);window.setEmpty=empty=>{state={...state,context:{...state.context,threads:empty?[]:[{id:'long',title:'Very long actual thread title '.repeat(12),projectName:'Long project name '.repeat(5),status:'Working'}]}};listeners.forEach(fn=>fn({float:state}))};window.setTranscript=revision=>{state={...state,lines:Array.from({length:60},(_,i)=>({id:'m-'+(i+revision),role:'assistant',text:'A real **formatted** reply '+(i+revision)+'. '+('Long conversation content. '.repeat(12)),approval:false}))};listeners.forEach(fn=>fn({float:state}))};window.extendLastLine=()=>{state={...state,lines:state.lines.map((line,i)=>i===59?{...line,text:line.text+' Streaming continuation. '.repeat(35)}:line)};listeners.forEach(fn=>fn({float:state}))};window.events=[];window.moves=[];window.pointerEvents=[];for(const type of ['pointerdown','pointermove','pointerup'])document.addEventListener(type,e=>window.pointerEvents.push({type:e.type,x:e.clientX,y:e.clientY,sx:e.screenX,sy:e.screenY,target:e.target.className}));window.forcePresentation=p=>{state={...state,presentation:p};listeners.forEach(fn=>fn({float:state}));};
 window.patchFloat=patch=>{state={...state,...patch};listeners.forEach(fn=>fn({float:state}))};
 window.apexDeck={popout:{onUpdate:fn=>{listeners.add(fn);return()=>listeners.delete(fn)},snapshot:async()=>{setTimeout(()=>listeners.forEach(fn=>fn({float:state})),80);return{float:{presentation:'pill'}}},assistantLayout:async()=>{},moveAssistant:async(_t,d)=>window.moves.push(d),sendAction:async(_t,a)=>{window.events.push(a);if(a.type==='assistant-pin'){state={...state,alwaysOnTop:a.on};listeners.forEach(fn=>fn({float:state}))}if(a.type==='assistant-present')window.forcePresentation(a.presentation);if(a.type==='assistant-active-thread'){state={...state,context:{...state.context,activeThreadId:a.threadId}};listeners.forEach(fn=>fn({float:state}))}if(a.type==='assistant-follow'){state={...state,context:{...state.context,followedThreadIds:a.threadIds}};listeners.forEach(fn=>fn({float:state}))}}}};
 await import('/src/main.tsx');
 window.geometry=()=>{const rect=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,width:r.width,height:r.height,bottom:r.bottom,right:r.right}};return{bar:rect(document.querySelector('.assistant-float-bar')),header:rect(document.querySelector('.assistant-float-context')),toggle:rect(document.querySelector('.assistant-float-thread-toggle')),picker:document.querySelector('.assistant-float-picker')?rect(document.querySelector('.assistant-float-picker')):null}};
 </script>`;
 const server=await createServer({cacheDir:path.join(temp,'vite-cache'),server:{port:0},logLevel:'error',plugins:[{name:'float-ui-test',configureServer(s){s.middlewares.use('/__float_ui',async(_q,res)=>{res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__float_ui',html))})}}]});await server.listen();
 const main=path.join(temp,'main.cjs');fs.writeFileSync(main,`const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');app.whenReady().then(async()=>{const win=new BrowserWindow({show:false,width:298,height:354,frame:false,webPreferences:{offscreen:true}});const run=c=>win.webContents.executeJavaScript(c);const frame=()=>run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');try{await win.loadURL('http://localhost:${server.httpServer.address().port}/__float_ui?assistant-float=token');let ready=false;for(let i=0;i<600;i++){if(await run('!!document.querySelector(".assistant-float-identity")&&document.querySelector(".assistant-float-identity").textContent.includes("Alfred")')){ready=true;break}await new Promise(r=>setTimeout(r,30))}assert.ok(ready,'float mounts real component');await frame();
 await run('document.querySelector(".assistant-float-more").click()');await frame();assert.equal(await run('document.querySelector(".assistant-float-menu button[aria-checked]")?.textContent'),'Keep on top');assert.equal(await run('document.querySelector(".assistant-float-menu button[aria-checked]").getAttribute("aria-checked")'),'false');await run('document.querySelector(".assistant-float-menu button[aria-checked]").click()');await frame();assert.deepEqual(await run('events.filter(e=>e.type==="assistant-pin")'),[{type:'assistant-pin',on:true}]);await run('document.querySelector(".assistant-float-more").click()');await frame();assert.equal(await run('document.querySelector(".assistant-float-menu button[aria-checked]").getAttribute("aria-checked")'),'true');await run('document.querySelector(".assistant-float-menu button[aria-checked]").click()');await frame();assert.deepEqual(await run('events.filter(e=>e.type==="assistant-pin").at(-1)'),{type:'assistant-pin',on:false});
 const before=await run('geometry()');await run('document.querySelector(".assistant-float-thread-toggle").click()');await frame();const open=await run('geometry()');assert.equal(open.bar.height,60);assert.equal(open.bar.right,before.bar.right);assert.equal(open.bar.bottom,before.bar.bottom);assert.equal(open.toggle.y,before.toggle.y);assert.equal(open.toggle.right,before.toggle.right);assert.ok(open.header.y<before.header.y);assert.ok(open.picker.x>=0,'production picker stays inside native298px viewport: '+JSON.stringify(open));assert.ok(open.picker.right<=298,'picker right edge stays inside native viewport');assert.equal(open.picker.width,282);const overflow=await run('(()=>{const box=document.querySelector(".assistant-float-picker").getBoundingClientRect();return [...document.querySelectorAll(".assistant-float-picker input,.assistant-float-picker button,.assistant-float-thread")].map(e=>({className:e.className,left:e.getBoundingClientRect().left,right:e.getBoundingClientRect().right})).filter(r=>r.left<box.left||r.right>box.right)})()');assert.deepEqual(overflow,[],'picker children are contained');assert.ok(Math.abs(open.header.bottom-open.picker.y)<=1);assert.ok(Math.abs(open.picker.bottom-open.bar.y)<=1);assert.equal(await run('document.activeElement.getAttribute("aria-label")'),'Search permitted open and closed threads');
 win.webContents.setZoomFactor(1.25);await frame();const zoomed=await run('geometry()');assert.ok(zoomed.picker.x>=0,'inherited native zoom must not push picker left: '+JSON.stringify(zoomed));assert.equal(zoomed.picker.x,zoomed.bar.x);assert.equal(zoomed.picker.width,zoomed.bar.width);assert.ok(zoomed.header.y>=0,'zoomed stack keeps header within viewport');const zoomedList=await run('(()=>{const e=document.querySelector(".assistant-float-thread-list");return{height:e.clientHeight,scrollHeight:e.scrollHeight}})()');assert.ok(zoomedList.height>0&&zoomedList.height<126&&zoomedList.scrollHeight>zoomedList.height,'reduced native space becomes internal list scroll');win.webContents.setZoomFactor(1);await frame();for(const skin of await run('skinIds')){for(const empty of [true,false]){await run('setTheme('+JSON.stringify(skin)+');setEmpty('+empty+')');await frame();const g=await run('geometry()');assert.equal(g.picker.x,g.bar.x,skin+' picker aligns with pill; empty='+empty+' '+JSON.stringify(g));assert.equal(g.picker.width,g.bar.width);assert.ok(g.picker.x>=0&&g.picker.right<=298,skin+' picker remains inside native viewport');const children=await run('(()=>{const box=document.querySelector(".assistant-float-picker").getBoundingClientRect();return [...document.querySelectorAll(".assistant-float-picker input,.assistant-float-picker button,.assistant-float-thread")].filter(e=>{const r=e.getBoundingClientRect();return r.left<box.left||r.right>box.right}).map(e=>e.className)})()');assert.deepEqual(children,[],skin+' empty/long-title children stay in picker');}}await run('document.querySelector(".assistant-float-thread-toggle").click()');await frame();assert.equal((await run('geometry()')).bar.bottom,before.bar.bottom);
 await run('forcePresentation("minimized")');await frame();const locate=()=>run('(()=>{const r=document.querySelector(".assistant-float-avatar").getBoundingClientRect();return{x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()');let p=await locate();win.webContents.focus();win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...p});await frame();win.webContents.sendInputEvent({type:'mouseMove',x:p.x-80,y:p.y});await frame();win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x:p.x-80,y:p.y});await frame();assert.equal(await run('document.querySelector(".assistant-float").dataset.presentation'),'minimized','drag does not activate');assert.ok(await run('moves.length>0'),'real browser pointer movement reaches native move bridge: '+JSON.stringify(await run('pointerEvents')));
 p=await locate();win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...p});win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...p});await frame();assert.equal(await run('document.querySelector(".assistant-float").dataset.presentation'),'pill','first fresh click after drag restores exactly once');
 await run('forcePresentation("minimized")');await frame();await run('document.querySelector(".assistant-float-avatar").focus()');win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});win.webContents.sendInputEvent({type:'char',keyCode:'Enter'});win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});await frame();assert.equal(await run('document.querySelector(".assistant-float").dataset.presentation'),'pill','keyboard Enter restores minimized avatar');
 await run('setTranscript(0)');await frame();await run('document.querySelector(".assistant-float-avatar").click()');await frame();const atBottom=()=>run('(()=>{const e=document.querySelector(".assistant-float-log");return e.scrollHeight>e.clientHeight&&Math.abs(e.scrollHeight-e.clientHeight-e.scrollTop)<=1})()');assert.ok(await atBottom(),'opening capped history shows the newest message');await run('document.querySelector(".assistant-float-log").scrollTop=0;document.querySelector(".assistant-float-chat header button").click()');await frame();await run('document.querySelector(".assistant-float-avatar").click()');await frame();assert.ok(await atBottom(),'reopening chat returns to latest');await run('setTranscript(1)');await frame();assert.ok(await atBottom(),'new message follows latest at the 60-message cap');await run('extendLastLine()');await frame();assert.ok(await atBottom(),'streaming final message follows new content without changing its ID or count');assert.equal(await run('!!document.querySelector(".assistant-float-log strong")'),true,'owner transcript renders rich text');assert.equal(await run('events.filter(e=>e.type==="assistant-call").length'),0,'visibility and drag never start a second microphone');
 const patch=async fields=>{await run('patchFloat('+JSON.stringify(fields)+')');await frame()};
 const readDraft=()=>run('document.querySelector(".assistant-float-composer textarea").value');
 const edit=async text=>{
   await run('document.querySelector(".assistant-float-composer textarea").select()');
   await win.webContents.insertText(text);
   await frame();
   assert.equal(await readDraft(),text);
 };
 const enter=async()=>{
   assert.equal(await run('document.activeElement.matches(".assistant-float-composer textarea")'),true);
   win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});
   win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});
   await frame();
 };
 const sends=()=>run('events.filter(e=>e.type==="assistant-send")');
 const disabled=()=>run('document.querySelector(".assistant-float-composer button[type=submit]").disabled');
 const submit=async text=>{
   const before=(await sends()).length;
   await edit(text);
   assert.equal(await disabled(),false);
   await enter();
   const actions=await sends();
   assert.equal(actions.length,before+1);
   const action=actions.at(-1);
   assert.equal(action.text,text);
   assert.ok(action.requestId);
   assert.equal(await readDraft(),text,'keep the draft until the owner confirms');
   assert.equal(await disabled(),true);
   return action.requestId;
 };
 for(const presentation of ['pill','chat']){
   await patch({presentation,offline:true,canQueue:false,paused:true,call:null});
   assert.equal(await run('document.querySelector(".assistant-float-identity [role=status]").textContent'),'Offline');
   const visible=await run('document.body.innerText');
   assert.equal(visible.match(/offline/gi)?.length,1);
 }
 await patch({error:'Storage full'});
 assert.equal(await run('document.querySelector(".assistant-float-problem").textContent'),'Storage full');
 await patch({error:'',paused:false});
 await edit('Keep offline');
 assert.equal(await disabled(),true);
 await enter();
 assert.deepEqual(await sends(),[],'Enter respects offline Send without queue support');
 assert.equal(await readDraft(),'Keep offline');

 await patch({offline:false,draft:'Keep offline'});
 assert.equal(await run('document.querySelector(".assistant-float-identity [role=status]").textContent'),'Here with you');
 const first=await submit('Send once');
 await enter();
 assert.equal((await sends()).length,1,'another Enter cannot repeat the pending send');
 await patch({draft:'',receipt:{requestId:'older',saved:true}});
 assert.equal(await readDraft(),'Send once','ignore a different receipt');
 assert.equal(await disabled(),true);
 await edit('Newer draft');
 await patch({draft:''});
 assert.equal(await readDraft(),'Newer draft','ignore a late empty owner update');
 await patch({draft:'',receipt:{requestId:first,saved:true}});
 assert.equal(await readDraft(),'Newer draft','success only clears the submitted draft');

 const failed=await submit('Retry this');
 await patch({draft:'Retry this',error:'Send failed',receipt:{requestId:failed,saved:false}});
 assert.equal(await readDraft(),'Retry this');
 assert.equal(await disabled(),false);
 assert.equal(await run('document.querySelector(".assistant-float-problem").textContent'),'Send failed');
 await enter();
 assert.equal((await sends()).at(-1).requestId,failed);
 await patch({draft:'Retry this',error:'',receipt:null});
 assert.equal(await disabled(),true);
 await patch({draft:'',receipt:{requestId:failed,saved:true}});
 assert.equal(await readDraft(),'');
 const retry=await submit('One more');
 await edit('Still typing');
 await patch({draft:'One more',error:'Send failed again',receipt:{requestId:retry,saved:false}});
 assert.equal(await readDraft(),'Still typing','failure leaves later edits alone');

 await patch({offline:true,canQueue:true,draft:'Still typing',error:''});
 const queued=await submit('Save offline');
 await patch({draft:'',receipt:{requestId:queued,saved:true},pendingLabel:'Queued on this device'});
 assert.equal(await readDraft(),'','confirmed storage clears an unchanged draft');
 await edit('Sent in the main window');
 await patch({draft:'Sent in the main window'});
 await patch({draft:''});
 assert.equal(await readDraft(),'','an acknowledged draft follows a newer owner clear even while focused');
 await run('window.originalSend=apexDeck.popout.sendAction;apexDeck.popout.sendAction=async(t,a)=>{await originalSend(t,a);if(a.type==="assistant-send")throw Error("owner gone")};true');
 await edit('Retain my request');
 await enter();
 const lostId=(await sends()).at(-1).requestId;
 assert.equal(await readDraft(),'Retain my request');
 assert.equal(await disabled(),false);
 await run('apexDeck.popout.sendAction=originalSend;true');
 await enter();
 assert.equal((await sends()).at(-1).requestId,lostId,'a bridge failure keeps the original request ID');
 await patch({draft:'',receipt:{requestId:lostId,saved:true}});
 assert.equal(await readDraft(),'');
 await run('[...document.querySelectorAll(".assistant-float-chat button")].find(b=>b.textContent.includes("Queued on this device")).click()');
 await frame();
 assert.equal(await run('events.filter(e=>e.type==="assistant-details").length'),1);
 app.exit(0)}catch(e){console.error(e.stack);app.exit(1)}});`);
 try{const result=await runElectronScenario(electron,main,temp,{timeoutMs:75000,attempts:1});assert.equal(result.code,0,result.output)}finally{await server.close();fs.rmSync(temp,{recursive:true,force:true})}
});
