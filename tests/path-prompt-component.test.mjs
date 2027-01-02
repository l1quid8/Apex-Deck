import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('the folder picker never chooses a path other than the one in its box', { timeout: 150000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'path-prompt-'));
  const html = `<html><body><div id="root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {PathPrompt} from '/src/PathPrompt.tsx'; import {pathPrompt} from '/src/typedPath.ts';
    const backend={listFolder:async at=>{
      if(at==='/nope')throw Error('Nothing is at /nope.');
      return {path:at??'/home/me',parent:'/',folders:[],files:['notes.md'],truncated:false};
    }};
    createRoot(document.getElementById('root')).render(React.createElement(PathPrompt,{backend}));
    window.answers=[];
    window.ask=kind=>{pathPrompt.ask({kind,title:'Pick'}).then(answer=>window.answers.push(answer))};
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'path-prompt-fixture', configureServer(server) { server.middlewares.use('/__path_prompt', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__path_prompt', html)); }); } }] });
  const main = path.join(temp, 'main.cjs');
  try {
    await server.listen();
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{
        const win=new BrowserWindow({show:false,width:760,height:700});
        const js=code=>win.webContents.executeJavaScript(code);
        const wait=async code=>{for(let i=0;i<300;i++){if(await js('!!('+code+')'))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timeout: '+code+' in '+await js('document.body.innerText'));};
        const type=value=>js('(()=>{const input=document.querySelector("input.mono");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,'+JSON.stringify(value)+');input.dispatchEvent(new Event("input",{bubbles:true}))})()');
        const main='document.querySelector("button.primary")';
        const label=text=>wait(main+'?.textContent==='+JSON.stringify(text)+'&&!'+main+'.disabled');
        const press=()=>js(main+'.click()');
        const box=()=>js('document.querySelector("input.mono").value');
        const row='document.querySelector(".folder-list button")';
        const alert='document.querySelector("[role=alert]")';
        try{
          await win.loadURL(${JSON.stringify(`http://localhost:${server.httpServer.address().port}/__path_prompt`)});
          await wait('window.ready');

          await js('window.ask("directory")');await label('Choose this folder');
          await type('/nope');await label('Go to folder');await press();
          await wait(alert);
          assert.equal(await box(),'/nope');
          await type('/work/app');await label('Go to folder');await press();
          await label('Choose this folder');
          assert.deepEqual(await js('window.answers'),[]);
          await press();await wait('window.answers.length===1');
          assert.deepEqual(await js('window.answers'),['/work/app']);

          await js('window.ask("file")');await wait(row);
          await js(row+'.click()');await label('Choose');
          const folder=await box();
          await type('/elsewhere');await label('Go to folder');
          await type('/nope');await press();await wait(alert);
          await js(row+'.click()');await label('Choose');
          assert.equal(await box(),folder);
          assert.equal(await js('!!'+alert),false);
          await press();await wait('window.answers.length===2');
          assert.equal(await js('window.answers[1]'),folder+'/notes.md');
          app.exit(0);
        }catch(error){console.error(error);app.exit(1);}
      });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
  }
});
