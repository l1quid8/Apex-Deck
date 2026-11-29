import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The design open action, clicked for real: design A from the Artifacts list,
// then design B from its chip in chat. Both must land in the one Design tab,
// and the composer's draft and TL;DR setting must be exactly as they were.

test('a design opens from Artifacts and from chat in the same tab, leaving the composer alone', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'design-open-'));
  const html = `<html><body><div id="root"></div><script type="module">
    import React,{useState} from 'react'; import {createRoot} from 'react-dom/client';
    import {RightPanel} from '/src/RightPanel.tsx';
    import {ArtifactsPanel} from '/src/ArtifactsPanel.tsx';
    import {DesignChip} from '/src/DesignChip.tsx';
    import {defaultPanel, openDesignTab, openTab} from '/src/rightPanelModel.ts';
    import '/src/styles.css'; import '/src/right-panel.css';
    const h=React.createElement;
    const version=(n)=>({n,source:'{"pages":[]}',by:'b1',seq:n,at:n});
    const file={artifacts:[
      {id:'a1',kind:'design',title:'Home',path:'design/home/canvas.json',versions:[version(1)]},
      {id:'a2',kind:'design',title:'Phone',path:'design/phone/canvas.json',versions:[version(2)]},
      {id:'a3',kind:'markdown',title:'Notes',path:'notes/readme.md',versions:[version(3)]},
    ]};
    const backend=new Proxy({},{get:(_t,key)=>{if(key==='then')return undefined;return()=>Promise.resolve(null);}});
    function Harness(){
      const [state,setState]=useState(()=>openTab(defaultPanel(),'artifacts',0));
      const [view,setView]=useState({artifactId:null,n:null,list:true});
      const [draft,setDraft]=useState('half-written note');
      const [tldr,setTldr]=useState(true);
      const openDesign=(p)=>setState(s=>openDesignTab(s,p,Date.now()));
      window.getState=()=>({tabs:state.tabs.map(t=>({kind:t.kind,designPath:t.designPath==null?null:t.designPath,active:t.id===state.active})),draft,tldr});
      const bodies={
        artifacts:()=>h(ArtifactsPanel,{file,view,onView:setView,onClose(){},overlay:false,nameOf:(id)=>id,colorOf:()=>'',onOpenLink(){},backend,problem:'',onOpenDesign:openDesign}),
        design:(tab)=>h('div',{className:'design-body','data-path':tab.designPath==null?'':tab.designPath},tab.designPath==null?'no design':tab.designPath),
      };
      return h('div',{style:{display:'flex',gap:16,alignItems:'flex-start'}},
        h('div',{style:{width:320}},
          h(DesignChip,{path:'design/phone/canvas.json',onOpen:openDesign}),
          h('textarea',{className:'draft',value:draft,onChange:(e)=>setDraft(e.target.value)}),
          h('label',null,h('input',{type:'checkbox',className:'tldr',checked:tldr,onChange:(e)=>setTldr(e.target.checked)}),' TL;DR')),
        h('div',{style:{width:420,height:520}},
          h(RightPanel,{state,onChange:setState,onClose(){},onFull(){},bodies})));
    }
    document.documentElement.dataset.deckTheme='flat';
    createRoot(document.getElementById('root')).render(h(Harness));
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'design-open-test', configureServer(server) { server.middlewares.use('/__design_open_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__design_open_test', html)); }); } }] });
  await server.listen();
  const url = `http://localhost:${server.httpServer.address().port}/__design_open_test`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{const win=new BrowserWindow({show:true,width:900,height:700,webPreferences:{contextIsolation:true,backgroundThrottling:false}});const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');const wait=async fn=>{for(let i=0;i<200;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out: '+fn+'; body='+await run(()=>document.body.innerText.slice(0,400)));};
      win.webContents.on('console-message',(_e,...args)=>console.log(...args));
      try{await win.loadURL(${JSON.stringify(url)});win.show();await wait(()=>window.ready&&document.querySelector('.design-chip')&&document.querySelectorAll('button').length>3);
        const before=await run(()=>window.getState());
        assert.equal(before.draft,'half-written note');assert.equal(before.tldr,true);
        await run(()=>{const row=[...document.querySelectorAll('button')].find(b=>b.textContent.trim().includes('Home'));if(!row)throw Error('no Home row: '+document.body.innerText.slice(0,300));row.click();});
        await wait(()=>document.querySelector('.design-body'));
        let state=await run(()=>window.getState());
        assert.equal(await run(()=>document.querySelector('.design-body').dataset.path),'design/home/canvas.json','A opens the canvas');
        assert.equal(state.tabs.filter(t=>t.kind==='design').length,1,'one Design tab');
        assert.equal(state.tabs.find(t=>t.active).kind,'design','the Design tab is in front');
        await run(()=>document.querySelector('.design-chip').click());
        await wait(()=>document.querySelector('.design-body')&&document.querySelector('.design-body').dataset.path==='design/phone/canvas.json');
        state=await run(()=>window.getState());
        assert.equal(await run(()=>document.querySelector('.design-body').dataset.path),'design/phone/canvas.json','B replaces A in the same tab');
        assert.equal(state.tabs.filter(t=>t.kind==='design').length,1,'still one Design tab');
        assert.equal(await run(()=>document.querySelector('.draft').value),'half-written note','draft is untouched');
        assert.equal(state.tldr,true,'TL;DR setting is untouched');
        app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
