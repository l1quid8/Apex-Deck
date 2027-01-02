import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('the phone pane says why New worktree and Clean up missing failed', { timeout: 120000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-worktree-errors-'));
  const html = `<div class="ph-app"><div id="root" class="phone-frame"></div></div><script type="module">
    import React from 'react';
    import {createRoot} from 'react-dom/client';
    import {WorktreesPane} from '/src/phone/WorktreesPane.tsx';
    const row = (path, more) => ({path, head:'abcd1234', branch:'main', main:false, locked:false, prunable:false, changes:0, task:false, copy:null, ...more});
    const listing = {root:'/p', items:[row('/p', {main:true}), row('/trees/gone', {branch:'gone', prunable:true})]};
    const backend = {
      async worktreeAdd() { throw Error("Preparing worktree (new branch 'taken')\\nfatal: a branch named 'taken' already exists"); },
      async worktreePrune() { throw Error("This folder isn't a Git repository."); },
    };
    createRoot(document.getElementById('root')).render(React.createElement(WorktreesPane, {
      backend, root:'/p', thread:'t', threadTitle:'Thread', project:'Project', machine:'Mac',
      state:{listing, mounted:'/p', error:'', async load(){}, mountedTo(){}},
      busyTurn:false, options:{}, onClose(){}, onNotice(){},
    }));
  </script>`;
  const server = await createServer({ cacheDir:path.join(temp,'cache'), server:{port:0}, logLevel:'error', plugins:[{
    name:'phone-worktree-errors-fixture',
    configureServer(s) { s.middlewares.use('/__phone_worktree_errors', async (_req,res) => {
      res.setHeader('Content-Type','text/html'); res.end(await s.transformIndexHtml('/__phone_worktree_errors',html));
    }); }
  }] });
  try {
    await server.listen();
    const main = path.join(temp,'main.cjs');
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{try {
        const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{offscreen:true,backgroundThrottling:false}});
        const run=code=>win.webContents.executeJavaScript(code);
        const wait=async code=>{for(let i=0;i<400;i++){if(await run(code))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+code);};
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__phone_worktree_errors');
        await wait('!!document.querySelector(".ph-wt-clean")');
        await run('document.querySelector(".ph-wt-clean").click()');
        await wait('!!document.querySelector(".ph-wt-body [role=alert]")');
        assert.equal(await run('document.querySelector(".ph-wt-body [role=alert]").textContent'),"This folder isn't a Git repository.");
        await run('document.querySelector(".ph-wt-add").click()');
        await wait('!!document.querySelector(".ph-wt-form")');
        assert.equal(await run('!!document.querySelector("[role=alert]")'),false,'an earlier failure does not follow into the form');
        await run('const input=document.querySelector(".ph-wt-form input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,"taken");input.dispatchEvent(new Event("input",{bubbles:true}))');
        await wait('!document.querySelector(".ph-wt-form button[type=submit]").disabled');
        await run('document.querySelector(".ph-wt-form button[type=submit]").click()');
        await wait('!!document.querySelector("[role=alert]")');
        assert.deepEqual(await run('[...document.querySelectorAll("[role=alert]")].map(el=>el.textContent)'),['That branch already exists. Choose another name, or switch to Existing branch.']);
        assert.equal(await run('document.querySelector(".ph-wt-form input").value'),'taken');
        win.destroy(); app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result = await runElectronScenario(electron,main,temp);
    assert.equal(result.code,0,result.output);
  } finally { await server.close(); fs.rmSync(temp,{recursive:true,force:true}); }
});
