// tests/design-popout.test.mjs
// A popped-out Design tab must not become a second canvas. With Home detached in
// its own window, opening Phone from chat docks that window: it closes, the tab
// comes back to the sidebar showing Phone, and the composer keeps its draft,
// attachment and TL;DR setting. Real ChatPane, real composer, real clicks.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('opening a design docks the popped-out window instead of stacking a second canvas', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'design-popout-'));
  const html = `<div id="root"></div><script type="module">
    import React, {useState} from 'react'; import {createRoot} from 'react-dom/client';
    import {ChatPane} from '/src/ChatPane.tsx'; import {RightPanel} from '/src/RightPanel.tsx';
    import {DesignPanel} from '/src/DesignPanel.tsx';
    import {getBackend} from '/src/backend.ts';
    import {defaultPanel,openTab,closeTab,closePanel,setFull} from '/src/rightPanelModel.ts';
    import {dockPoppedDesign} from '/src/popoutModel.ts';
    import '/src/styles.css'; import '/src/clay-theme.css';
    const h=React.createElement;
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:3},
      transcript:[{id:'m1',seq:1,speaker:{kind:'bot',id:'bot'},text:'Here is the phone design.',at:1}],
      changes:[{seq:0,by:'bot',path:'design/Phone/canvas.json',added:1,removed:0}]};
    const design=(id,title,path,at)=>({id,kind:'design',title,path,versions:[{n:1,source:'{"pages":[]}',by:'bot',seq:1,at}]});
    const artifacts={version:1,artifacts:[design('a1','Home','design/Home/canvas.json',1),design('a2','Phone','design/Phone/canvas.json',2)]};
    const base=await getBackend();
    // Only now: getBackend() reads window.apexDeck to choose the desktop bridge,
    // and this fake popout bridge must not stand in for the whole preload API.
    window.__closed=[];
    window.apexDeck={popout:{close:async token=>{window.__closed.push(token);},update:async()=>{}}};
    const backend={...base,host:undefined,
      roomCreate:async()=>({recovery_seq:1,...snapshot,usage:{},changes:snapshot.changes}),
      roomState:async()=>({recovery_seq:1,snapshot,active:[],approvals:[]}),
      roomClose:async()=>{},roomSteps:async()=>null,
      onRoomEvent:async()=>()=>{},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},
      artifactsLoad:async()=>artifacts,artifactsSave:async()=>null,
      saveAttachment:async(_id,name)=>'/tmp/project/attachments/'+name};
    // Home is detached: its tab has left the strip and lives in the popped-out list.
    const poppedAtStart=[{token:'tok-design',id:'design',tab:{id:'design',kind:'design',usedAt:0,designPath:'design/Home/canvas.json'},spot:{index:1,active:'artifacts'}}];
    function Fixture(){
      const [panel,setPanel]=useState(()=>({...openTab(defaultPanel(),'artifacts',0),open:true}));
      const [popped,setPopped]=useState(poppedAtStart);
      const [slot,setSlot]=useState(null);
      // The same decision App makes: dock the detached window, then open the design it was showing.
      const openDesign=designPath=>{
        const next=dockPoppedDesign(panel,popped,designPath,Date.now());
        if(next.closeToken!==null){setPopped(next.popped);window.apexDeck.popout.close(next.closeToken).catch(()=>{});}
        setPanel(next.panel);
      };
      const host={slot,target:'one',open:panel.open&&panel.active==='artifacts',full:panel.full,overlay:false,free:true,
        show:()=>setPanel(p=>({...openTab(p,'artifacts',1),open:true})),close:()=>setPanel(p=>closeTab(p,'artifacts')),setFull:f=>setPanel(p=>setFull(p,f))};
      window.fixture={get panel(){return panel;},get popped(){return popped;}};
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
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'design-popout-test', configureServer(server) { server.middlewares.use('/__design_popout', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__design_popout', html)); }); } }] });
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
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__design_popout');
        await wait("document.querySelector('.composer textarea')");
        // Composer state that must survive the docking.
        await run("const t=document.querySelector('.composer textarea');const s=Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype,'value').set;s.call(t,'half-written note');t.dispatchEvent(new Event('input',{bubbles:true}));");
        await frame();
        await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').click()");await frame();
        assert.equal(await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').getAttribute('aria-pressed')"),'true','TL;DR on before opening');
        await run("const dt=new DataTransfer();dt.items.add(new File(['note'],'note.txt',{type:'text/plain'}));document.querySelector('.composer').dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:dt}));");
        await wait("document.querySelectorAll('.attachments .attachment').length===1");
        // Home is detached: the sidebar shows no design canvas at all.
        assert.equal(await run("document.querySelectorAll('.design-panel').length"),0,'no canvas in the sidebar while Home is detached');
        assert.equal(await run("fixture.popped.length"),1,'Home is detached before the click');
        // Open Phone from the message that made it.
        await run("[...document.querySelectorAll('.design-chip')].find(b=>b.textContent.includes('Phone')).click()");
        await wait("document.querySelector('.design-panel .design-title')");
        assert.equal(await run("document.querySelector('.design-panel .design-title').textContent.trim()"),'Phone','the sidebar shows Phone, not Home');
        assert.deepEqual(await run("window.__closed"),['tok-design'],'the detached window was closed');
        assert.equal(await run("fixture.popped.length"),0,'it is no longer detached');
        assert.equal(await run("fixture.panel.tabs.filter(t=>t.kind==='design').length"),1,'exactly one Design tab, not two canvases');
        // Nothing about the composer moved.
        assert.equal(await run("document.querySelector('.composer textarea').value"),'half-written note','draft kept');
        assert.equal(await run("document.querySelector('button[aria-label=\\"TL;DR mode\\"]').getAttribute('aria-pressed')"),'true','TL;DR kept');
        assert.equal(await run("document.querySelectorAll('.attachments .attachment').length"),1,'attachment kept');
        console.log('DESIGN_POPOUT_OK');
      }catch(error){console.error('FAILED',error&&error.stack||error);process.exitCode=1;}
      app.exit(process.exitCode||0);
    });
  `);
  try { const result = await runElectronScenario(electron, main, temp, { timeoutMs: 180000 }); assert.equal(result.code, 0, result.output); }
  finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
