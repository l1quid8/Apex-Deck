import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The real desktop agent form and the real phone agent sheet.
test('roles are ticked, saved, reopened and cleared on desktop and phone', { timeout: 150000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-roles-form-'));
  const html = `<html><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {AgentsSection} from '/src/AgentsSection.tsx'; import {AgentSheet} from '/src/phone/AgentSheet.tsx'; import {getBackend} from '/src/backend.ts'; import '/src/styles.css';
    const root=createRoot(document.getElementById('test-root'));
    const f=window.fixture={saved:null,change:null,profiles:[{id:'a',display_name:'Ana',persona:'',access:'read',effort:null,backend:{kind:'open_ai_compatible',base_url:'https://own.example/v1',model:'first',api_key_env:'OWN_API_KEY'}}]};
    const backend={...await getBackend(),demo:false,supports:()=>true,apiKeyStatus:async names=>names.map(()=>'saved'),apiModels:async()=>[{id:'first'}],onProvidersChanged:async()=>()=>{},providerList:async()=>[]};
    function render(){root.render(React.createElement(AgentsSection,{agents:[],backend,profiles:f.profiles,disabledProviders:[],onChange:next=>{f.saved=f.profiles=next;render();}}));}
    render();
    window.showPhone=async()=>{await import('/src/phone/phone.css');root.render(React.createElement('div',{className:'ph-app',style:{width:390}},React.createElement(AgentSheet,{agent:f.profiles[0],others:[],templates:[],templatesProblem:'',saveProblem:'',saving:false,onSave:change=>{f.change=change;},onDelete(){}})));};
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'roles-form', configureServer(server) { server.middlewares.use('/__roles_form', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__roles_form', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{ try {
      const win=new BrowserWindow({show:false,width:1000,height:900});
      const run=code=>win.webContents.executeJavaScript(code);
      const until=async(code,what)=>{for(let i=0;i<500;i++){if(await run(code))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out: '+(what||code)+' '+await run('document.body.innerText.slice(0,1500)'));};
      const button=label=>'[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==='+JSON.stringify(label)+')';
      const press=async label=>{await until('!!'+button(label),label);await run(button(label)+'.click()');};
      const ticks=()=>run('[...document.querySelectorAll("[role=group][aria-label=Roles] [role=checkbox]")].map(b=>b.getAttribute("aria-checked")==="true")');
      const tick=async n=>{await run('document.querySelectorAll("[role=group][aria-label=Roles] [role=checkbox]")['+n+'].click()');};
      const edit=async()=>{await until('!!document.querySelector(".agent-card-actions button")','the card');await run('document.querySelector(".agent-card-actions button:first-child").click()');await until('!!document.querySelector("[aria-label=Roles]")','the roles');};
      const saveForm=async()=>{await run('window.fixture.saved=null');await press('Save changes');await until('!!window.fixture.saved','the save');return run('window.fixture.saved[0]');};
      await win.loadURL('http://localhost:${server.httpServer.address().port}/__roles_form');
      await until('window.ready');

      await edit();
      assert.deepEqual(await ticks(),[false,false,false,false]);
      assert.equal('roles' in await saveForm(),false,'an agent saved without ticking gains no field');

      await edit();await tick(3);await tick(2);
      // Another provider keeps the ticks.
      await run('[...document.querySelectorAll(".agent-providers[aria-label=Provider] button")].find(b=>b.textContent.includes("Your own script")).click()');
      assert.deepEqual(await ticks(),[false,false,true,true]);
      await press('Cancel');
      await edit();
      assert.deepEqual(await ticks(),[false,false,false,false],'Cancel discards them');

      await tick(3);await tick(2);
      let saved=await saveForm();
      assert.deepEqual(saved.roles,['worker','auditor']);assert.equal(saved.access,'read');
      await edit();
      assert.deepEqual(await ticks(),[false,false,true,true]);
      await run('(()=>{const i=document.querySelector("input[name=name]");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(i,"Anya");i.dispatchEvent(new Event("input",{bubbles:true}));})()');
      saved=await saveForm();
      assert.deepEqual([saved.display_name,saved.roles],['Anya',['worker','auditor']]);
      await edit();await tick(2);await tick(3);
      assert.equal('roles' in await saveForm(),false,'clearing all removes the field');

      // The phone sheet, at 390px.
      await run('window.showPhone()');
      await until('!!document.querySelector(".ph-role")','the phone rows');
      await tick(0);
      assert.deepEqual(await ticks(),[true,false,false,false]);
      const rows=await run('[...document.querySelectorAll(".ph-role")].map(row=>{const box=row.querySelector(".agent-role-box").getBoundingClientRect(),text=row.querySelector(".agent-role-text").getBoundingClientRect();return [row.getBoundingClientRect().height,box.left-text.right]})');
      for(const [height,gap] of rows){assert.ok(height>=44,'row height '+height);assert.ok(gap>=0,'text runs under the box');}
      await press('Save agent');
      assert.deepEqual(await run('window.fixture.change.draft.roles'),['orchestrator']);
      app.exit(0);
    } catch(error){console.error(error);app.exit(1);} });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 60000 });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true }); }
});
