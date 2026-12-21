import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('desktop clocks leave a settled transcript alone', {timeout: 125000}, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-idle-'));
  const server = await createServer({cacheDir:path.join(temp, 'cache'), server:{port:0}, logLevel:'error'});
  try {
    await server.listen();
    const main = path.join(temp, 'idle.cjs');
    const fixture = () => {
      const panes = [{id:'p', kind:'chat', title:'History', workspaceId:'w'}];
      const workspaces = [{id:'w', path:'/tmp/project', name:'Project'}];
      localStorage.setItem('apex-deck.demo.session.v1', JSON.stringify({
        version:1, canvasVersion:1, workspaces, panes, profiles:[], activeWorkspace:'w', focusedPane:'p', section:'threads'
      }));
      const transcript = Array.from({length:120}, (_,seq) => ({seq, speaker:{kind:'human'}, text:'Example '+seq, at:Date.now()}));
      localStorage.setItem('apex-deck.demo.room.p', JSON.stringify({participants:[], transcript, options:{}, seq:120, last:[]}));
      window.stamps = 0;
      const original = Date.prototype.toLocaleString;
      Date.prototype.toLocaleString = function(...args) { window.stamps++; return original.apply(this,args); };
    };
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron'), assert=require('node:assert/strict');
      const wait=ms=>new Promise(r=>setTimeout(r,ms));
      app.whenReady().then(async()=>{
        const w=new BrowserWindow({show:false,webPreferences:{backgroundThrottling:false}});
        const c=w.webContents;
        await c.loadURL('about:blank');
        c.debugger.attach('1.3');
        await c.debugger.sendCommand('Page.enable');
        await c.debugger.sendCommand('Page.addScriptToEvaluateOnNewDocument',{source:${JSON.stringify('('+fixture.toString()+')()')}});
        await c.loadURL('http://127.0.0.1:${server.httpServer.address().port}');
        const rows=()=>c.executeJavaScript('document.querySelectorAll(".message-time").length');
        for(let n=0;n<100&&await rows()!==120;n++)await wait(100);
        assert.equal(await rows(),120);
        await wait(1500);
        await c.executeJavaScript('window.stamps=0');
        await wait(2400);
        assert.ok(await c.executeJavaScript('window.stamps')<120,'clock reformatted the entire chat');
        await c.executeJavaScript('window.stamps=0;document.querySelector("[data-message-more]").click()');
        await wait(250);
        assert.equal(await c.executeJavaScript('document.querySelector("[data-message-more]").ariaExpanded'),'true');
        assert.ok(await c.executeJavaScript('window.stamps')<120,'opening one menu reformatted the entire chat');
        app.exit(0);
      }).catch(e=>{console.error(e);app.exit(1)});
    `);
    const result = await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  } finally {
    await server.close();
    fs.rmSync(temp,{recursive:true,force:true});
  }
});
