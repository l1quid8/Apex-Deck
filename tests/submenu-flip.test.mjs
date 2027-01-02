import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('a submenu opens beside its parent menu, flipping left at the window edge', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'submenu-flip-'));
  // The shapes of the thread menu's real submenus: Copy › has muted side text, Project › ends in a wrapping note.
  const html = `<div id="root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {MenuList} from '/src/Menu.tsx';
    import '/src/styles.css';
    const h=React.createElement;
    const entries=[
      {key:'copy',label:'Copy',submenu:[{key:'markdown',label:'Copy as Markdown'},{key:'path',label:'Copy folder path',side:'/srv/projects/a-rather-long-folder-name/checkout'}]},
      {key:'project',label:'Project',submenu:[{key:'one',label:'Website',side:'Build server'},{key:'note',label:'Picking one starts a new thread or a fork there. This thread stays on this computer.',note:true,separated:true}]},
    ];
    const root=createRoot(document.getElementById('root'));let n=0;
    window.openMenu=x=>root.render(h(MenuList,{key:++n,id:'m',entries,anchor:{x,y:20},onClose(){}}));
    window.ready=true;
  </script>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'submenu-flip', configureServer(s) { s.middlewares.use('/__submenu_flip', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__submenu_flip', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,useContentSize:true,width:900,height:600,webPreferences:{offscreen:true}});
      const run=c=>win.webContents.executeJavaScript(c);
      const frame=()=>run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
      const show=async(x,key)=>{
        await run('openMenu('+x+')');await frame();
        await run('document.querySelector("[data-key='+key+']").click()');await frame();
        return run('(()=>{const box=s=>{const r=document.querySelector(s).getBoundingClientRect();return {left:r.left,right:r.right,width:r.width}};return {item:box("[data-key='+key+']"),sub:box(".pane-submenu"),window:innerWidth}})()');
      };
      const near=(a,b)=>Math.abs(a-b)<1;
      try{
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__submenu_flip');
        for(let i=0;i<1500;i++){if(await run('window.ready===true'))break;await new Promise(r=>setTimeout(r,20));}
        for(const key of ['copy','project']){
          const roomy=await show(20,key);
          assert.ok(near(roomy.sub.left,roomy.item.right+4),key+' right '+JSON.stringify(roomy));
          // Against the right edge, and with only part of the submenu's width free beside it.
          for(const x of [660,460]){
            const edge=await show(x,key);
            assert.ok(near(edge.sub.right,edge.item.left-4),key+' flipped at '+x+' '+JSON.stringify(edge));
            assert.ok(near(edge.sub.width,roomy.sub.width),key+' full width at '+x+' '+JSON.stringify(edge));
          }
        }
        // Neither side fits in a narrow pop-out: stay inside the window.
        win.setContentSize(360,600);await frame();
        for(const key of ['copy','project']){
          const narrow=await show(120,key);
          assert.ok(narrow.sub.left>=8&&narrow.sub.right<=narrow.window-8+0.5,key+' narrow '+JSON.stringify(narrow));
        }
        app.exit(0);
      }catch(error){console.error(error);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
