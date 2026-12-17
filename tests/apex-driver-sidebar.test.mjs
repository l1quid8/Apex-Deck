import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('ApexDriver opens from a narrow or wide sidebar without touching the draft', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-driver-rail-'));
  const html = `<div id="root"></div><textarea>Unsent text</textarea><script type="module">
    import React from 'react';
    import {createRoot} from 'react-dom/client';
    import {ProjectSidebar} from '/src/Sidebar.tsx';
    import '/src/styles.css';
    import '/src/glass-theme.css';
    window.fixture = {calls:[], errors:[], enabled:false};
    window.apexDeck = {apexDriver:{
      available:async()=>fixture.enabled,
      reveal:async(...args)=>{fixture.calls.push(args);return !fixture.fail;}
    }};
    const root=createRoot(document.getElementById('root'));
    window.renderRail = enabled => {
      fixture.enabled=enabled;
      root.render(React.createElement(ProjectSidebar,{
        key:String(enabled), backend:{}, hosts:[], panes:[], workspaces:[], deleting:new Set(),
        section:'work', style:{height:350,width:180}, onLauncherError:message=>fixture.errors.push(message)
      }));
    };
    renderRail(false);
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error',
    plugins: [{ name: 'driver-rail', configureServer(s) {
      s.middlewares.use('/__driver_rail', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await s.transformIndexHtml('/__driver_rail', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron');
      const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{
        const win=new BrowserWindow({show:false,webPreferences:{offscreen:true}});
        const run=fn=>win.webContents.executeJavaScript('('+fn+')()');
        const wait=async fn=>{
          for(let i=0;i<400;i++){
            if(await run(fn)) return;
            await new Promise(r=>setTimeout(r,25));
          }
          throw Error('Timed out: '+fn);
        };
        try{
          await win.loadURL('http://localhost:${server.httpServer.address().port}/__driver_rail');
          await wait(()=>!!document.querySelector('.rail-version'));
          assert.equal(await run(()=>!!document.querySelector('.apex-driver-launcher')),false);
          await run(()=>renderRail(true));
          await wait(()=>!!document.querySelector('[aria-label="Open ApexDriver"]'));
          const rows=await run(()=>{
            const rail=document.querySelector('.rail'), result=[];
            for(const theme of ['classic','glass']) for(const width of [160,180,280]){
              document.documentElement.dataset.deckTheme=theme;
              rail.style.width=width+'px';
              const rects=Array.from(rail.querySelector('.rail-controls').children,el=>el.getBoundingClientRect());
              result.push([theme,width,rects.length===4 && rects[0].width>=30 &&
                rects[0].left>=rail.getBoundingClientRect().left && rects[3].right<=rail.getBoundingClientRect().right &&
                rects.every((rect,i)=>i===0||rect.left>=rects[i-1].right)]);
            }
            document.querySelector('.apex-driver-launcher').click();
            return result;
          });
          assert.ok(rows.every(row=>row[2]),JSON.stringify(rows));
          await wait(()=>fixture.calls.length===1&&!document.querySelector('.apex-driver-launcher').disabled);
          await run(()=>{fixture.fail=true;document.querySelector('.apex-driver-launcher').click()});
          await wait(()=>fixture.errors.length===1);
          assert.deepEqual(await run(()=>fixture.calls),[[],[]]);
          assert.equal(await run(()=>document.querySelector('textarea').value),'Unsent text');
          app.exit(0);
        }catch(error){ console.error(error.stack);app.exit(1); }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 30000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
