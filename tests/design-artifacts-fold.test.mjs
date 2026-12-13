// tests/design-artifacts-fold.test.mjs
// A design written inside an isolated bot copy folds into the main folder after
// `participant_idle`. ChatPane must still collect it into Artifacts when the
// post-fold `changed` event arrives, and silently backfill saved design changes
// that missed live collection so the user can always open them in Design.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('post-fold design changes and saved design changes appear in Artifacts and open in Design', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'design-artifacts-fold-'));
  const html = `<div id="root"></div><script type="module">
    import React, {useState} from 'react'; import {createRoot} from 'react-dom/client';
    import {ChatPane} from '/src/ChatPane.tsx'; import {RightPanel} from '/src/RightPanel.tsx';
    import {DesignPanel} from '/src/DesignPanel.tsx';
    import {getBackend} from '/src/backend.ts';
    import {defaultPanel,openTab,closeTab,closePanel,setFull,openDesignTab} from '/src/rightPanelModel.ts';
    import '/src/styles.css'; import '/src/clay-theme.css';
    const h=React.createElement;
    const bot={id:'bot',display_name:'Bot',persona:'',access:'full',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:3},
      transcript:[{id:'m1',seq:1,speaker:{kind:'bot',id:'bot'},text:'Earlier design.',at:1}],
      changes:[{seq:1,by:'bot',path:'design/saved-board/canvas.json',added:1,removed:0}]};
    const disk=new Map([
      ['design/saved-board/canvas.json',JSON.stringify({name:'Saved Board',pages:[{id:'p1',name:'Main'}],artboards:[]})],
    ]);
    let savedArtifacts={version:1,artifacts:[]};
    const base=await getBackend();
    const backend={...base,host:undefined,
      roomCreate:async()=>({recovery_seq:1,...snapshot,usage:{},changes:snapshot.changes}),
      roomState:async()=>({recovery_seq:1,snapshot,active:[],approvals:[]}),
      roomClose:async()=>{},roomSteps:async()=>null,
      onRoomEvent:async cb=>{window.emitRoom=event=>cb('one',event);return ()=>{};},
      onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},
      artifactsLoad:async()=>savedArtifacts,
      artifactsLoadVersioned:async()=>({revision:JSON.stringify(savedArtifacts),file:savedArtifacts}),
      artifactsSaveVersioned:async(_room,next,revision)=>{
        const current=JSON.stringify(savedArtifacts);
        if(revision!==current)return {status:'conflict',revision:current,file:savedArtifacts};
        savedArtifacts=next;window.savedArtifacts=next;
        return {status:'saved',revision:JSON.stringify(next),file:next};
      },
      workspaceRead:async(file)=>disk.get(file)??null};
    window.putDisk=(file,source)=>disk.set(file,source);
    window.savedArtifacts=savedArtifacts;
    function Fixture(){
      const [panel,setPanel]=useState(()=>({...openTab(defaultPanel(),'artifacts',0),open:false}));
      const [slot,setSlot]=useState(null);
      const openDesign=designPath=>setPanel(p=>({...openDesignTab(p,designPath,Date.now()),open:true}));
      const host={slot,target:'one',open:panel.open&&panel.active==='artifacts',full:panel.full,overlay:false,free:true,
        show:()=>setPanel(p=>({...openTab(p,'artifacts',1),open:true})),close:()=>setPanel(p=>closeTab(p,'artifacts')),setFull:f=>setPanel(p=>setFull(p,f))};
      window.fixture={openArtifacts:()=>setPanel(p=>({...openTab(p,'artifacts',2),open:true})),panel};
      return h('div',{style:{display:'flex',height:'100vh'}},
        h('main',{style:{flex:1,minWidth:0}},h('section',{className:'pane',style:{height:'100%'}},
          h('header',{className:'pane-head'},h('div',{className:'pane-counts'})),
          h(ChatPane,{pane:{id:'one',workspaceId:'w',kind:'chat',title:'one'},cwd:'/tmp/project',agents:[],backend,focused:true,visible:true,
            onOpenDesign:openDesign,artifactsHost:host,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[]}))),
        h('aside',{style:{width:440,minHeight:0,flex:'none'}},h(RightPanel,{state:panel,onChange:setPanel,onClose:()=>setPanel(closePanel),onFull:host.setFull,
          bodies:{artifacts:()=>h('div',{ref:setSlot,className:'right-artifacts-slot'}),design:tab=>h(DesignPanel,{designPath:tab.designPath})}})));
    }
    createRoot(document.getElementById('root')).render(h(Fixture));
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'vite-cache'),
    server: { port: 0 },
    logLevel: 'error',
    plugins: [{
      name: 'design-artifacts-fold-test',
      configureServer(server) {
        server.middlewares.use('/__design_artifacts_fold', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await server.transformIndexHtml('/__design_artifacts_fold', html));
        });
      },
    }],
  });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1200,height:850,webPreferences:{offscreen:true}});
      const run=code=>win.webContents.executeJavaScript(code);
      const wait=async code=>{for(let i=0;i<400;i++){if(await run(code))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out: '+code);};
      try{
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__design_artifacts_fold');
        // 1. Saved design change is backfilled silently into Artifacts (panel stays closed).
        await wait("window.savedArtifacts.artifacts.some(a=>a.path==='design/saved-board/canvas.json')");
        assert.equal(await run("document.querySelector('.design-title')"),null,'silent backfill does not hijack the side panel');
        // 2. Live bot-copy turn: participant_idle fires BEFORE fold lands on disk, then post-fold changed arrives.
        await run("window.emitRoom({type:'turn_started',id:'bot'});window.emitRoom({type:'changed',id:'bot',change:{path:'design/folded-studio/canvas.json',added:1,removed:0,diff:''}});window.emitRoom({type:'participant_idle',id:'bot'});");
        await new Promise(r=>setTimeout(r,100));
        assert.equal(await run("window.savedArtifacts.artifacts.some(a=>a.path==='design/folded-studio/canvas.json')"),false,'not collected before fold writes to disk');
        await run("window.putDisk('design/folded-studio/canvas.json',JSON.stringify({name:'Folded Studio',pages:[{id:'p1',name:'Canvas'}],artboards:[]}));window.emitRoom({type:'changed',id:'bot',change:{path:'design/folded-studio/canvas.json',added:1,removed:0,diff:''}});");
        await wait("window.savedArtifacts.artifacts.some(a=>a.path==='design/folded-studio/canvas.json')");
        // 3. Post-fold design opens in Design, and both designs appear in Artifacts list.
        await wait("document.querySelector('.design-title')&&document.querySelector('.design-title').textContent==='folded-studio'");
        await run("window.fixture.openArtifacts()");
        await wait("document.querySelector('.right-artifacts-slot .artifacts-title')");
        await run("document.querySelector('.right-artifacts-slot .artifacts-title').click()");
        await wait("[...document.querySelectorAll('.right-artifacts-slot button')].some(b=>b.textContent.includes('saved-board'))");
        await wait("[...document.querySelectorAll('.right-artifacts-slot button')].some(b=>b.textContent.includes('folded-studio'))");
        await run("[...document.querySelectorAll('.right-artifacts-slot button')].find(b=>b.textContent.includes('saved-board')).click()");
        await wait("document.querySelector('.design-title')&&document.querySelector('.design-title').textContent==='saved-board'");
        app.exit(0);
      }catch(e){console.error(e.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
