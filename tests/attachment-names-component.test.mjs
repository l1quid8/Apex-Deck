import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The real ChatPane in a hidden window: files dropped on it and picked from Files.
test('attachments show short names, and only files that attached join Recent files', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'attachment-names-'));
  const html = `<html><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {ChatPane} from '/src/ChatPane.tsx'; import {getBackend} from '/src/backend.ts'; import '/src/styles.css';
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const state=()=>({recovery_seq:1,snapshot:{participants:[bot],options:{policy:'mention',max_bot_hops:3},transcript:[]},active:[],approvals:[]});
    window.fixture={drop:null,copies:{}};
    const backend={...await getBackend(),
      roomCreate:async()=>state().snapshot, roomState:async()=>state(), roomClose:async()=>{}, roomSteps:async()=>null,
      onRoomEvent:async()=>()=>{}, onPtyData:async()=>()=>{}, onPtyExit:async()=>()=>{},
      onFileDrop:async fn=>{window.fixture.drop=fn;return()=>{};},
      // Each copy waits until the test finishes it.
      copyAttachment:(_room,path)=>new Promise((resolve,reject)=>{window.fixture.copies[path]={resolve,reject};}),
    };
    const work={project:{id:'w1',name:'project',path:'/tmp/project',hostId:'local',hostName:'This Mac',tint:'#888'},started:false,picker:[],workRows:[],servers:[],
      choose(){},newProject(){},noProject(){},copyOn(){},addServer(){},browseFile:async()=>window.fixture.browse};
    createRoot(document.getElementById('test-root')).render(React.createElement(ChatPane,{pane:{id:'r1',workspaceId:'w1',kind:'chat',title:'Thread'},cwd:'/tmp/project',agents:[],backend,focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[],work}));
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'attachment-names-test', configureServer(server) { server.middlewares.use('/__attachment_names_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__attachment_names_test', html)); }); } }] });
  await server.listen();
  const url = `http://localhost:${server.httpServer.address().port}/__attachment_names_test`;
  // Runs in Electron. Paths are made up; String.raw keeps their backslashes.
  const scenario = async (win, assert) => {
    const run = code => win.webContents.executeJavaScript(code);
    const wait = async (code, what) => { for (let i = 0; i < 800; i++) { if (await run(code)) return; await new Promise(r => setTimeout(r, 25)); } throw Error('Timed out: ' + what + ' ' + await run('document.body.innerText.slice(0,800)')); };
    const chips = () => run("[...document.querySelectorAll('.attachments .attachment')].map(a=>a.textContent)");
    const recent = () => run("JSON.parse(localStorage.getItem('apex-deck.recent-files.v1')||'[]').map(f=>f.path)");
    const finish = async (file, how, value) => { await run('window.fixture.copies[' + JSON.stringify(file) + '].' + how + '(' + JSON.stringify(value) + ')'); await new Promise(r => setTimeout(r, 50)); };
    await wait("!!window.fixture?.drop && document.querySelector('textarea')?.disabled===false", 'ready composer');
    const winFile = String.raw`C:\example\shots\shot.png`, winFolder = String.raw`C:\example\designs`;
    const macFile = '/tmp/example/notes.md', macFolder = '/tmp/example/assets/', failed = '/tmp/example/huge.bin';
    await run("{const b=document.querySelector('textarea').parentElement.getBoundingClientRect();window.fixture.drop(" + JSON.stringify([winFile, winFolder, macFile, macFolder, failed]) + ",b.left+5,b.top+5);}");
    await wait("document.querySelectorAll('.attachments .attachment').length===5", 'five chips');
    const names = await chips();
    ['shot.png', 'designs', 'notes.md', 'assets', 'huge.bin'].forEach((name, i) => {
      assert.ok(names[i].includes(name) && !/[\\/]/.test(names[i]), 'short name ' + name + ' in ' + names[i]);
    });
    assert.deepEqual(await recent(), [], 'nothing is remembered before its copy finishes');
    await finish(macFile, 'resolve', '/data/notes.md');
    await finish(winFile, 'resolve', String.raw`C:\data\shot.png`);
    await finish(winFolder, 'resolve', String.raw`C:\data\designs` + '/');
    await finish(macFolder, 'resolve', '/data/assets/');
    await finish(failed, 'reject', 'too big');
    assert.deepEqual((await recent()).sort(), [winFile, macFile].sort(), 'original paths of the files only');
    // Browse all, from the Work bar's Files list.
    const picked = String.raw`C:\example\picked.txt`;
    await run('window.fixture.browse=' + JSON.stringify(picked));
    await run("document.querySelector('.tray-chip.files').click()");
    const browse = "[...document.querySelectorAll('.tray-pop.files button')].find(b=>b.textContent.includes('Browse all'))";
    await wait('!!' + browse, 'Files list');
    await run(browse + '.click()');
    await wait('!!window.fixture.copies[' + JSON.stringify(picked) + ']', 'picked file copying');
    assert.ok((await chips()).some(n => n.includes('picked.txt') && !n.includes('example')));
    assert.equal((await recent()).includes(picked), false);
    await finish(picked, 'resolve', String.raw`C:\data\picked.txt`);
    assert.equal((await recent())[0], picked);
  };
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      try {
        const win=new BrowserWindow({show:false,width:1000,height:800,webPreferences:{contextIsolation:true}});
        await win.loadURL(${JSON.stringify(url)});
        await (${scenario.toString()})(win,assert);
        app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
