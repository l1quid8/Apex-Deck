import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The desktop's real agent form, on a machine that keeps API providers.
test('an agent picks a provider, and its models and key stay with that provider', { timeout: 150000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-form-providers-'));
  const html = `<html><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {AgentsSection} from '/src/AgentsSection.tsx'; import {getBackend} from '/src/backend.ts'; import '/src/styles.css';
    const root=createRoot(document.getElementById('test-root'));
    const agent=(id,display_name,base_url,api_key_env)=>({id,display_name,persona:'',access:'read',effort:null,backend:{kind:'open_ai_compatible',base_url,model:'first',api_key_env}});
    const lab={id:'lab',name:'Lab',baseUrl:'https://lab.example/v1',keyName:'PROVIDER_LAB_0123456789ABCDEF_API_KEY',key:'saved',agents:[]};
    const f=window.fixture={calls:[],saved:null,list:[lab],profiles:[agent('a','Ana',lab.baseUrl,lab.keyName),agent('b','Ben',lab.baseUrl,lab.keyName),agent('c','Cy','https://own.example/v1','OWN_API_KEY')]};
    const note=(...call)=>f.calls.push(call);
    const backend={...await getBackend(),demo:false,supports:()=>true,
      apiKeyStatus:async names=>names.map(()=>'saved'),
      apiKeySave:async name=>{note('apiKeySave',name);},
      apiModels:async(url,key)=>{note('apiModels',url,key);return [{id:'own-model'}];},
      onProvidersChanged:async()=>()=>{},
      providerList:async()=>structuredClone(f.list),
      providerModels:async id=>{note('providerModels',id);return [{id:id+'-model'}];},
      providerSave:async input=>{note('providerSave',input);const row={id:'new',name:input.name,baseUrl:input.baseUrl,keyName:'PROVIDER_NEW_FEDCBA9876543210_API_KEY',key:'missing',agents:[]};f.list=[...f.list,row];return row;},
      providerKeySet:async(id,address,key)=>{note('providerKeySet',id,address,key);const row={...f.list.find(p=>p.id===id),key:'saved'};f.list=f.list.map(p=>p.id===id?row:p);return row;},
    };
    function render(){root.render(React.createElement(AgentsSection,{agents:[],backend,profiles:f.profiles,disabledProviders:['ollama'],onChange:next=>{f.saved=f.profiles=next;render();}}));}
    render();
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'provider-form', configureServer(server) { server.middlewares.use('/__provider_form', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__provider_form', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{ try {
      const win=new BrowserWindow({show:false,width:1000,height:900});
      const run=code=>win.webContents.executeJavaScript(code);
      const until=async(code,what)=>{for(let i=0;i<500;i++){if(await run(code))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out: '+(what||code)+' '+await run('JSON.stringify(window.fixture)+document.body.innerText.slice(0,1500)'));};
      const button=label=>'[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==='+JSON.stringify(label)+')';
      const press=async label=>{await until('!!'+button(label),label);await run(button(label)+'.click()');};
      const field=name=>'document.querySelector("input[name='+name+']")';
      const type=async(name,text)=>{await until('!!'+field(name),name);await run('(()=>{const i='+field(name)+';Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(i,'+JSON.stringify(text)+');i.dispatchEvent(new Event("input",{bubbles:true}));})()');};
      const calls=name=>run('window.fixture.calls.filter(c=>c[0]==='+JSON.stringify(name)+')');
      const edit=async(row)=>{if(await run('!!'+button('← Back')))await run(button('← Back')+'.click()');await until('document.querySelectorAll(".agent-card-actions button:first-child").length===3','the cards');await run('document.querySelectorAll(".agent-card-actions button:first-child")['+row+'].click()');};
      await win.loadURL('http://localhost:${server.httpServer.address().port}/__provider_form');
      await until('window.ready');

      // Two agents on one provider: each gets its models, and only the provider's id is sent for them.
      await edit(0);
      await until('window.fixture.calls.filter(c=>c[0]==="providerModels").length===1','the first list');
      assert.equal(await run('!!'+field('base-url')+'||!!'+field('api-key')),false,'no address or key to fill in');
      await edit(1);
      await until('window.fixture.calls.filter(c=>c[0]==="providerModels").length===2','the second list');
      await press('Save changes');await until('!!window.fixture.saved','the save');
      let agent=await run('window.fixture.saved[1].backend');
      assert.deepEqual([agent.base_url,agent.api_key_env,agent.model],['https://lab.example/v1','PROVIDER_LAB_0123456789ABCDEF_API_KEY','first'],'saving moves nothing');

      // An address no provider has stays the agent's own.
      await edit(2);
      await until('window.fixture.calls.some(c=>c[0]==="apiModels"&&c[1].includes("own")&&c[2]==="OWN_API_KEY")','its own list');
      await run('window.fixture.saved=null');
      await press('Save changes');await until('!!window.fixture.saved','the save');
      agent=await run('window.fixture.saved[2].backend');
      assert.deepEqual([agent.base_url,agent.api_key_env],['https://own.example/v1','OWN_API_KEY']);

      // A new provider: its key goes to the machine once, by its id and address, and leaves the page.
      await edit(0);
      await press('+Add provider');
      await press('Other');
      await type('provider-name','New');await type('provider-address','https://new.example/v1');await type('provider-key','fixture');
      await press('Add');
      await until('!document.querySelector(".provider-dialog")','the dialog to close');
      assert.deepEqual(await calls('providerKeySet'),[['providerKeySet','new','https://new.example/v1','fixture']]);
      assert.deepEqual(await calls('apiKeySave'),[]);
      assert.equal(await run('[...document.querySelectorAll("input")].some(i=>i.value==="fixture")'),false);
      await until('window.fixture.calls.some(c=>c[0]==="providerModels"&&c[1]==="new")','its models');
      app.exit(0);
    } catch(error){console.error(error);app.exit(1);} });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 40000 });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true }); }
});
