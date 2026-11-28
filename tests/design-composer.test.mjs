// tests/design-composer.test.mjs
// The design open action, through Deck's own composer: type a draft, attach a
// file, turn on TL;DR, then open one design from Artifacts and another from the
// message that made it. Both land in the same Design tab and none of the three
// composer states move. Real ChatPane, real composer, real clicks.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('opening designs keeps the draft, the attachment and the TL;DR setting', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'design-composer-'));
  const html = `<div id="root"></div><script type="module">
    import React, {useState} from 'react'; import {createRoot} from 'react-dom/client';
    import {ChatPane} from '/src/ChatPane.tsx'; import {RightPanel} from '/src/RightPanel.tsx';
    import {DesignPanel} from '/src/DesignPanel.tsx';
    import {getBackend} from '/src/backend.ts';
    import {defaultPanel,openTab,closeTab,closePanel,setFull,openDesignTab} from '/src/rightPanelModel.ts';
    import '/src/styles.css'; import '/src/clay-theme.css';
    const h=React.createElement;
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:3},
      transcript:[{id:'m1',seq:1,speaker:{kind:'bot',id:'bot'},text:'Previous reply.',at:1}],
      changes:[]};
    const design=(id,title,path,at)=>({id,kind:'design',title,path,versions:[{n:1,source:'{"pages":[]}',by:'bot',seq:1,at}]});
    const artifacts={version:1,artifacts:[design('a1','Home','design/Home/canvas.json',1),design('a2','Phone','design/Phone/canvas.json',2)]};
    const base=await getBackend();
    const backend={...base,host:undefined,
      roomCreate:async()=>({recovery_seq:1,...snapshot,usage:{},changes:snapshot.changes}),
      roomState:async()=>({recovery_seq:1,snapshot,active:[],approvals:[]}),
      roomClose:async()=>{},roomSteps:async()=>null,
      onRoomEvent:async cb=>{window.emitRoom=event=>cb('one',event);return ()=>{};},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},
      artifactsLoad:async()=>artifacts,artifactsSave:async()=>null,
      saveAttachment:async(_id,name)=>'/tmp/project/attachments/'+name};
    function Fixture(){
      const [panel,setPanel]=useState(()=>({...openTab(defaultPanel(),'artifacts',0),open:true}));
      const [slot,setSlot]=useState(null);
      const openDesign=designPath=>setPanel(p=>openDesignTab(p,designPath,Date.now()));
      const host={slot,target:'one',open:panel.open&&panel.active==='artifacts',full:panel.full,overlay:false,free:true,
        show:()=>setPanel(p=>({...openTab(p,'artifacts',1),open:true})),close:()=>setPanel(p=>closeTab(p,'artifacts')),setFull:f=>setPanel(p=>setFull(p,f))};
      window.fixture={panel,openDesign,openArtifacts:()=>setPanel(p=>({...openTab(p,'artifacts',2),open:true}))};
      return h('div',{style:{display:'flex',height:'100vh'}},
        h('main',{style:{flex:1,minWidth:0}},h('section',{className:'pane',style:{height:'100%'}},
          h('header',{className:'pane-head'},h('div',{className:'pane-counts'})),
          h(ChatPane,{pane:{id:'one',workspaceId:'w',kind:'chat',title:'one'},cwd:'/tmp/project',agents:[],backend,focused:true,visible:true,
            onOpenDesign:openDesign,artifactsHost:host,followArtifacts:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[]}))),
        h('aside',{style:{width:440,minHeight:0,flex:'none'}},h(RightPanel,{state:panel,onChange:setPanel,onClose:()=>setPanel(closePanel),onFull:host.setFull,
          bodies:{artifacts:()=>h('div',{ref:setSlot,className:'right-artifacts-slot'}),design:tab=>h(DesignPanel,{designPath:tab.designPath})}})));
    }
    createRoot(document.getElementById('root')).render(h(Fixture));
  </script>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'design-composer-test', configureServer(server) { server.middlewares.use('/__design_composer', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__design_composer', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1200,height:850,webPreferences:{offscreen:true}});
      const run=code=>win.webContents.executeJavaScript(code);
      const frame=()=>run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
      const wait=async code=>{for(let i=0;i<400;i++){if(await run(code))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out: '+code);};
      try{
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__design_composer');
        await wait("document.querySelector('.composer textarea')");
        // A draft, typed into the real composer.
        await run("const t=document.querySelector('.composer textarea');const s=Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype,'value').set;s.call(t,'half-written note');t.dispatchEvent(new Event('input',{bubbles:true}));");
        await frame();
        // TL;DR on.
        await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').click()");await frame();
        assert.equal(await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').getAttribute('aria-pressed')"),'true','TL;DR on before opening');
        // A real attachment, through the composer's own drop path.
        await run("const dt=new DataTransfer();dt.items.add(new File(['note'],'note.txt',{type:'text/plain'}));document.querySelector('.composer').dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:dt}));");
        await wait("document.querySelectorAll('.attachments .attachment').length===1");
        // Design A, from the Artifacts list.
        await run("fixture.openArtifacts()");await wait("document.querySelector('.right-artifacts-slot .artifacts-title')");
        await run("document.querySelector('.right-artifacts-slot .artifacts-title').click()");await frame();
        await run("[...document.querySelectorAll('.right-artifacts-slot button')].find(b=>b.textContent.includes('Home')).click()");
        await wait("document.querySelector('.design-title')&&document.querySelector('.design-title').textContent==='Home'");
        await run("window.emitRoom({type:'changed',id:'bot',change:{path:'design/Phone/canvas.json',added:1,removed:0,diff:''}});window.emitRoom({type:'message_added',message:{id:'m2',seq:2,speaker:{kind:'bot',id:'bot'},text:'Here is the phone design.',at:2}})");
        await wait("document.querySelector('.design-chip')");
        assert.equal(await run("document.querySelector('.design-chip').closest('[data-seq]').dataset.seq"),'2','the fresh reply owns the badge');
        // Design B, from the message that made it.
        await wait("document.querySelector('.design-chip')");
        await run("document.querySelector('.design-chip').click()");await frame();
        await wait("document.querySelector('.design-title').textContent==='Phone'");
        assert.equal(await run("fixture.panel.tabs.filter(t=>t.kind==='design').length"),1,'still one Design tab');
        assert.equal(await run("document.querySelector('.composer textarea').value"),'half-written note','the draft survived');
        assert.equal(await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').getAttribute('aria-pressed')"),'true','TL;DR survived');
        assert.equal(await run("document.querySelectorAll('.attachments .attachment').length"),1,'the attachment survived');
        console.log('Design A from Artifacts, design B from chat: one Design tab, draft, attachment and TL;DR intact');app.exit(0);
      }catch(e){console.error(e.stack);app.exit(1);}
    });
  `);
  try { const result = await runElectronScenario(electron, main, temp); assert.equal(result.code, 0, result.output); }
  finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
