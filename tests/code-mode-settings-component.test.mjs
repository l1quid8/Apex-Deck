import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('one control saves to every machine, shows failures and differences, and follows changes made elsewhere', { timeout: 180000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'code-mode-controls-'));
  const html = `<html><body><div id="root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {SharedSetting} from '/src/SharedSetting.tsx';
    import {SharedSettings} from '/src/sharedSettings.ts';
    const machine=(id,name)=>{const listeners=new Set();const m={id,name,mode:'auto',calls:[],fail:'',online:true,
      emit(mode){m.mode=mode;for(const cb of listeners)cb({apexCodeMode:mode});},
      backend:{onSettingsChanged:async cb=>{listeners.add(cb);return()=>listeners.delete(cb);},
        async call(cmd,args){if(cmd==='settings_load')return {apexCodeMode:m.mode};
          m.calls.push([cmd,args]);if(m.fail)throw Error(m.fail);
          if(m.hold)await new Promise(resolve=>m.release=resolve);
          m.mode=args.enabled?'auto':'off';return {mode:m.mode};}}};return m;};
    const mac=machine('mac','Mac'),vps=machine('vps','VPS');
    const shared=new SharedSettings(localStorage);
    window.fixture={mac,vps,update(){shared.setMachines([mac,vps].map(({id,name,online,backend})=>({id,name,online,backend})));}};
    window.fixture.update();
    createRoot(document.getElementById('root')).render(React.createElement(SharedSetting,{shared,setting:'codeMode'}));
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error', plugins: [{ name: 'code-mode-test', configureServer(server) { server.middlewares.use('/__code_mode_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__code_mode_test', html)); }); } }] });
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/__code_mode_test`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{const win=new BrowserWindow({show:false,webPreferences:{nodeIntegration:false,contextIsolation:true,backgroundThrottling:false}});
      win.webContents.on('console-message',(_event,_level,message)=>console.log(message));
      const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
      const wait=async(fn,label)=>{for(let i=0;i<200;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,30));}throw Error('Timed out: '+label);};
      const flip=()=>run(()=>document.querySelector('[role=switch]').click());
      const press=async text=>win.webContents.executeJavaScript('[...document.querySelectorAll("button")].find(b=>b.textContent==='+JSON.stringify(text)+').click()');
      const tags=()=>run(()=>[...document.querySelectorAll('.shared-tags button')].map(b=>b.textContent));
      try{await win.loadURL(${JSON.stringify(url)});await wait(()=>window.ready&&document.querySelector('[role=switch]')?.checked,'load');
        await run(()=>{window.fixture.mac.hold=true;});await flip();
        await wait(()=>document.querySelector('[role=switch]').disabled,'a save under way disables the control');
        await run(()=>{window.fixture.mac.hold=false;window.fixture.mac.release();});
        await wait(()=>!document.querySelector('[role=switch]').checked&&!document.querySelector('[role=switch]').disabled,'both confirmed Off');
        assert.deepEqual(await run(()=>[window.fixture.mac.mode,window.fixture.vps.mode]),['off','off']);assert.deepEqual(await tags(),[]);
        await run(()=>{window.fixture.vps.fail='Raising access is only allowed from a paired device on this Linux host';});await flip();
        await wait(()=>document.querySelector('.shared-tag.failed'),'the refusal has a tag');
        assert.deepEqual(await tags(),['Change VPS from your phone']);assert.equal(await run(()=>document.querySelector('[role=switch]').checked),true);
        await run(()=>{window.fixture.vps.fail='';});await press('Change VPS from your phone');
        await wait(()=>document.activeElement.textContent==='Try VPS again','the focus goes to what the tag opened');
        assert.match(await run(()=>document.querySelector('.shared-why').textContent),/paired device/);
        await run(()=>{document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));});
        await wait(()=>document.activeElement.textContent==='Change VPS from your phone','Escape closes it and the focus comes back');
        await press('Change VPS from your phone');await press('Try VPS again');
        await wait(()=>window.fixture.vps.mode==='auto'&&!document.querySelector('.shared-tag'),'the retry clears the tag');
        await wait(()=>document.activeElement===document.querySelector('[role=switch]'),'the focus goes to the switch once the tag is gone');
        await run(()=>window.fixture.vps.emit('off'));await wait(()=>document.querySelector('.shared-tag')?.textContent==='Off on VPS','a change made there shows');
        await press('Off on VPS');await press('Match VPS');await wait(()=>window.fixture.vps.mode==='auto','match');
        await run(()=>{window.fixture.vps.online=false;window.fixture.update();});await flip();
        await wait(()=>document.querySelector('.shared-tag')?.textContent==="VPS when it's back",'waiting');
        assert.equal(await run(()=>window.fixture.vps.mode),'auto');
        await run(()=>{window.fixture.vps.online=true;window.fixture.update();});
        await wait(()=>window.fixture.vps.mode==='off'&&!document.querySelector('.shared-tag'),'it catches up');
        assert.ok(await run(()=>window.fixture.vps.calls.every(c=>c[0]==='settings_code_mode_set')));
        console.log('CODE_MODE_CONTROLS_OK');win.destroy();app.exit(0);
      }catch(e){console.error(e.stack);win.destroy();app.exit(1);}});
  `);
  try { const result = await runElectronScenario(electron, main, temp, { timeoutMs: 60000 }); assert.equal(result.code, 0, result.output); assert.match(result.output, /CODE_MODE_CONTROLS_OK/); }
  finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true }); }
});
