import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('Edit connection and the older Add window explain a bad port and show a good one in the command', { timeout: 120000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'connection-port-'));
  const html = `<html><body><div id="root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {ConnectionDialog} from '/src/ConnectionDialog.tsx'; import '/src/styles.css';
    const root=createRoot(document.getElementById('root'));
    const host={id:'one',name:'Existing',remote:true,ssh:'old-box',command:'apex-daemon',daemonHostId:'one-daemon'};
    const f=window.fixture={calls:[],mount(kind){f.calls=[];root.render(React.createElement(ConnectionDialog,{key:Math.random(),mode:kind==='edit'?{kind:'edit',hostId:'one'}:{kind:'add',fill:{name:'box',ssh:'me@box'}},hosts:[host],api,onClose(){},onSaved(){}}))}};
    const api={list:async()=>[host],add:async fields=>{f.calls.push(['add',fields]);return [host]},check:async fields=>{f.calls.push(['check',fields]);return {daemonHostId:'one-daemon'}},update:async(id,fields)=>{f.calls.push(['update',fields]);return {ok:true,hosts:[host]}}};
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'connection-port-fixture', configureServer(server) { server.middlewares.use('/__connection_port', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__connection_port', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:760,height:880,webPreferences:{contextIsolation:true}});
      const run=(fn,...args)=>win.webContents.executeJavaScript('('+fn.toString()+')(...'+JSON.stringify(args)+')');
      const wait=async(fn,...args)=>{for(let i=0;i<300;i++){if(await run(fn,...args))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timeout: '+fn);};
      const type=value=>run(value=>{const input=document.querySelector('[data-field="port"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,value);input.dispatchEvent(new Event('input',{bubbles:true}));},value);
      const read=()=>run(()=>{const q=s=>document.querySelector(s);const input=q('[data-field="port"]');const error=document.getElementById(input.getAttribute('aria-describedby'));return {mode:input.inputMode,invalid:input.getAttribute('aria-invalid'),role:error?.getAttribute('role')??null,error:error?.textContent??null,test:q('[data-act="test"]').disabled,save:q('[data-act="save"]').disabled,preview:q('small.conn-cmd').textContent,hint:q('.connection-dialog p code')?.textContent??null,retarget:!!q('.conn-retarget')}});
      // requestSubmit without a button reaches the save step even while Save is disabled.
      const submit=()=>run(async()=>{document.querySelector('form').requestSubmit();await new Promise(r=>setTimeout(r,50));return window.fixture.calls});
      try{
        await win.loadURL(${JSON.stringify(`http://localhost:${server.httpServer.address().port}/__connection_port`)});
        await wait(()=>window.ready);
        for(const kind of ['edit','add']){
          const target=kind==='edit'?'old-box':'me@box';
          await run(kind=>window.fixture.mount(kind),kind);
          await wait(target=>document.querySelector('[data-field="ssh"]')?.value===target,target);
          for(const value of ['0','70000','22.5','22e']){
            await type(value);
            assert.deepEqual(await read(),{mode:'numeric',invalid:'true',role:'alert',error:'Enter a whole number from 1 to 65535, or leave it blank to use SSH configuration.',test:true,save:true,preview:'ssh '+target+' apex-daemon --stdio --attach',hint:kind==='add'?'ssh '+target:null,retarget:false},kind+' '+value);
            assert.deepEqual(await submit(),[],kind+' must not send '+value);
          }
          for(const value of ['','1','22','65535','2222']){
            await type(value);
            const flag=value?'-p '+value+' ':'';
            assert.deepEqual(await read(),{mode:'numeric',invalid:null,role:null,error:null,test:false,save:false,preview:'ssh '+flag+target+' apex-daemon --stdio --attach',hint:kind==='add'?'ssh '+flag+target:null,retarget:kind==='edit'&&!!value},kind+' '+value);
          }
          const calls=await submit();
          assert.equal(calls.length,1);
          assert.equal(calls[0][1].port,2222);
        }
        win.setContentSize(760,320);
        await run(()=>window.fixture.mount('edit'));
        await wait(()=>window.innerHeight<=320&&document.querySelector('[data-field="port"]')?.value==='');
        await type('0');
        const box=await run(()=>{const form=document.querySelector('form');form.scrollTop=0;const top=form.getBoundingClientRect().top;form.scrollTop=form.scrollHeight;return {top,bottom:form.getBoundingClientRect().bottom,saveBottom:document.querySelector('[data-act="save"]').getBoundingClientRect().bottom,height:window.innerHeight,scrolled:form.scrollTop}});
        assert.ok(box.top>=0&&box.bottom<=box.height&&box.saveBottom<=box.height&&box.scrolled>0,JSON.stringify(box));
        app.exit(0);
      }catch(e){console.error(e.stack);app.exit(1)}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); }
});
