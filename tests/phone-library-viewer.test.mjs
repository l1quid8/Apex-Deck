import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The real phone Library and CSS in Chromium; only the machine and the share sheet are faked.
test('phone Library viewer keeps zoom and Save / Share in the normal bar', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-library-viewer-'));
  const html = `<html><head><meta name="viewport" content="width=device-width"><style>body{margin:0}html,body,#test-root{height:100%}</style></head><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {Capacitor} from '@capacitor/core';
    import {PhoneLibrary} from '/src/phone/PhoneLibrary.tsx'; import '/src/styles.css'; import '/src/phone/phone.css';
    const canvas = document.createElement('canvas'); canvas.width=800; canvas.height=1400;
    canvas.getContext('2d').fillRect(0,0,800,1400);
    const png = new Uint8Array(await (await fetch(canvas.toDataURL())).arrayBuffer());
    const items = [['a.png','image'],['b.mp4','video'],['c.mp3','audio']].map(([file,kind],i)=>({file,kind,path:'/lib/'+file,source:'chat',room:'t1',by:'Test bot',created:3-i,bytes:1000}));
    const fx = window.fixture = {native:false, shares:[], downloads:[], removed:[], canShare:true, error:null, hold:false, pending:[]};
    Capacitor.isNativePlatform = () => fx.native;
    Object.defineProperty(navigator,'canShare',{configurable:true,value:()=>fx.canShare});
    Object.defineProperty(navigator,'share',{configurable:true,value:async data=>{fx.shares.push(data.files.map(f=>[f.name,f.type,f.size>0]));if(fx.error)throw Object.assign(new Error('no'),{name:fx.error});}});
    HTMLAnchorElement.prototype.click = function(){fx.downloads.push(this.download);};
    const backend = {libraryList:async()=>items, libraryRemove:async file=>{fx.removed.push(file);},
      readAttachment:async()=>{if(fx.hold)await new Promise(resolve=>fx.pending.push(resolve));return png;}};
    const connection = {get:()=>({status:{kind:'connected'}}),subscribe:()=>()=>{}};
    const machines = [{id:'local',name:'Test Mac',backend,connection}];
    createRoot(document.getElementById('test-root')).render(React.createElement('div',{className:'ph-app'},React.createElement('div',{className:'phone-frame'},
      React.createElement(PhoneLibrary,{machines,threads:[{id:'t1',workspaceId:'w'}],workspaces:[{id:'w',name:'Work'}],onOpenThread(){}}))));
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'phone-library-test', configureServer(server) { server.middlewares.use('/__phone_library_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__phone_library_test', html)); }); } }] });
  await server.listen();
  const url = `http://localhost:${server.httpServer.address().port}/__phone_library_test`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:390,height:800,useContentSize:true,webPreferences:{contextIsolation:true}});
      win.webContents.on('console-message',(_e,...args)=>console.log(...args));
      const js=code=>win.webContents.executeJavaScript(code);
      const wait=async code=>{for(let i=0;i<250;i++){if(await js(code)) return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out: '+code+' '+await js('document.body.innerHTML.slice(0,2000)'));};
      const names=()=>js('[...document.querySelectorAll(".ph-lib-viewer button")].map(b=>b.getAttribute("aria-label")||b.textContent)');
      const button=label=>'[...document.querySelectorAll(".ph-lib-viewer button")].find(b=>(b.getAttribute("aria-label")||b.textContent)==='+JSON.stringify(label)+')';
      const press=async label=>{await js(button(label)+'.click()');await new Promise(r=>setTimeout(r,30));};
      const fixture=code=>js('(()=>{const f=window.fixture;'+code+'})()');
      const tile=index=>js('document.querySelectorAll(".ph-lib-tile")['+index+'].click()');
      const loaded='!!document.querySelector(".ph-lib-viewer-image :is(img,video,audio)")';
      const alert='document.querySelector(".ph-lib-viewer [role=alert]")?.textContent??null';
      const zoom=['Zoom out','Zoom in','Fit'];
      const normal=['Save / Share','Open thread','Delete','Close'];
      // Resizing the content through device emulation works the same in a hidden window on every OS.
      const size=async(width,height)=>{win.webContents.enableDeviceEmulation({screenPosition:'mobile',screenSize:{width,height},viewSize:{width,height},viewPosition:{x:0,y:0},deviceScaleFactor:1,scale:1});await wait('innerWidth==='+width+'&&innerHeight==='+height);await new Promise(r=>setTimeout(r,150));};
      const reachable=()=>js('(()=>{const view=document.querySelector(".ph-lib-viewer");const media=view.querySelector(".ph-lib-viewer-image").getBoundingClientRect();return {media:media.height>=100,hidden:[...view.querySelectorAll("button")].filter(b=>{const r=b.getBoundingClientRect();const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return !(r.left>=0&&r.right<=innerWidth&&r.bottom<=innerHeight&&r.height>=44&&(hit===b||b.disabled));}).map(b=>b.textContent)};})()');
      try {
        await win.loadURL(${JSON.stringify(url)});
        await wait('window.ready && document.querySelectorAll(".ph-lib-tile").length===3');

        // Zoom waits for the picture.
        await fixture('f.hold=true');
        await tile(0);
        await wait('!!document.querySelector(".ph-lib-viewer")');
        for(const label of [...zoom,'Save / Share']) assert.equal(await js(button(label)+'.disabled'),true,label+' waits for the picture');
        await wait('window.fixture.pending.length>0');
        await fixture('f.hold=false;f.pending.splice(0).forEach(r=>r())');
        await wait(loaded);
        for(const label of [...zoom,'Save / Share']) assert.equal(await js(button(label)+'.disabled'),false,label);
        await press('Close');

        for(const [index,file,type,noun] of [[0,'a.png','image/png','picture'],[1,'b.mp4','video/mp4','video'],[2,'c.mp3','audio/mpeg','song']]){
          await fixture('f.native=false;f.canShare=true;f.error=null;f.shares=[];f.downloads=[]');
          await tile(index); await wait(loaded);
          const expected=index===0?[...zoom,...normal]:normal;
          assert.deepEqual(await names(),expected,noun+' normal bar');
          for(const [width,height] of [[320,640],[390,800],[667,320]]){
            await size(width,height);
            assert.deepEqual(await reachable(),{media:true,hidden:[]},noun+' at '+width+'x'+height);
          }
          await size(390,800);

          await press('Delete');
          assert.deepEqual(await names(),['Delete','Cancel'],noun+' delete question');
          assert.equal(await js('document.querySelector(".ph-lib-viewer-ask").textContent.startsWith("Delete this picture?")'),true);
          for(const [width,height] of [[320,640],[667,320]]){
            await size(width,height);
            assert.deepEqual(await reachable(),{media:true,hidden:[]},noun+' question at '+width+'x'+height);
          }
          await size(390,800);
          await press('Cancel');
          assert.deepEqual(await names(),expected);
          assert.deepEqual(await fixture('return f.removed'),[]);

          await press('Save / Share');
          assert.deepEqual(await fixture('return f.shares'),[[[file,type,true]]]);
          await fixture('f.error="AbortError"');
          await press('Save / Share');
          assert.equal(await js(alert),null,'closing the share sheet says nothing');

          // In the app there is no download to fall back on.
          await fixture('f.native=true;f.error="NotAllowedError"');
          await press('Save / Share');
          assert.equal(await js(alert),"This phone can't share this "+noun+" from the app. Open it on Test Mac.");
          await fixture('f.error=null');
          await press('Save / Share');
          assert.equal(await js(alert),null,'a later share clears the message');
          await fixture('f.canShare=false');
          await press('Save / Share');
          assert.match(await js(alert),/can't share/);
          assert.deepEqual(await reachable(),{media:true,hidden:[]},noun+' with the message');
          assert.deepEqual(await fixture('return f.downloads'),[]);

          // A browser that can't share keeps the download.
          await fixture('f.native=false');
          await press('Save / Share');
          assert.deepEqual(await fixture('return f.downloads'),[file]);
          assert.equal(await js(alert),null);
          await press('Close');
        }

        await tile(0); await wait(loaded);
        await press('Delete'); await press('Delete');
        await wait('!document.querySelector(".ph-lib-viewer")');
        assert.deepEqual(await fixture('return f.removed'),['a.png']);
        console.log('Phone Library viewer checks passed'); app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
