import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The desktop's real agent form on its Agents page, with a machine that notes which key each provider is asked with.
test('the agent form keeps a key with its provider, and picture settings with a picture model', { timeout: 150000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-form-provider-'));
  const html = `<html><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {AgentsSection} from '/src/AgentsSection.tsx'; import {getBackend} from '/src/backend.ts'; import '/src/styles.css';
    const root=createRoot(document.getElementById('test-root'));
    const painter={id:'painter',display_name:'Painter',persona:'',access:'read',effort:null,media:{aspect_ratio:'16:9'},backend:{kind:'open_ai_compatible',base_url:'https://api.venice.ai/api/v1',model:'flux',api_key_env:'VENICE_API_KEY'}};
    const f=window.fixture={asked:[],saved:null,profiles:[painter],reset(){f.asked=[];f.saved=null;f.profiles=[painter];render();}};
    const backend={...await getBackend(),demo:false,providerList:undefined,
      apiKeyStatus:async names=>names.map(name=>name==='VENICE_API_KEY'?'saved':'missing'),
      apiKeySave:async()=>{},
      apiModels:async(url,key)=>{f.asked.push([url,key]);return url.includes('venice')?[{id:'flux',kind:'image'},{id:'flux-2',kind:'image'},{id:'qwen'}]:[{id:'other'}];},
    };
    let n=0;
    function render(){root.render(React.createElement(AgentsSection,{key:n,agents:[],backend,profiles:f.profiles,disabledProviders:[],onChange:next=>{f.saved=f.profiles=next;render();}}));}
    f.fresh=()=>{n++;f.reset();};
    render();
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'agent-form', configureServer(server) { server.middlewares.use('/__agent_form', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__agent_form', html)); }); } }] });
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
      const type=async(name,text)=>{await run('(()=>{const i='+field(name)+';Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(i,'+JSON.stringify(text)+');i.dispatchEvent(new Event("input",{bubbles:true}));})()');};
      const edit=async()=>{await run('window.fixture.fresh()');await press('Edit');await until('!!'+field('base-url'),'the form');};
      const saved=async()=>{await press('Save changes');await until('!!window.fixture.saved','the save');return run('window.fixture.saved[0]');};
      await win.loadURL('http://localhost:${server.httpServer.address().port}/__agent_form');
      await until('window.ready');

      // Another provider's address: List models and Save must not take Venice's key along.
      await edit();
      assert.equal(await run(field('key-env')+'.value'),'VENICE_API_KEY');
      await press('List models');await until('/Found 3 models/.test(document.body.innerText)');
      await type('base-url','https://api.example.com/v1');
      assert.equal(await run(field('key-env')+'.value'),'','the key name stayed with Venice');
      await press('List models');await until('/Found 1 model/.test(document.body.innerText)');
      const asked=await run('window.fixture.asked');
      assert.deepEqual(asked.filter(([url])=>url.includes('example')),[['https://api.example.com/v1',null]]);
      assert.ok(asked.some(([url,key])=>url.includes('venice')&&key==='VENICE_API_KEY'),'Venice itself was asked with its key');
      let agent=await saved();
      assert.equal(agent.backend.api_key_env,null);
      assert.equal(agent.media,undefined,'and its picture choices were for Venice');

      // Back at Venice's address, its key is back.
      await edit();
      await type('base-url','https://api.example.com/v1');await type('base-url','https://api.venice.ai/api/v1/');
      assert.equal(await run(field('key-env')+'.value'),'VENICE_API_KEY');
      agent=await saved();
      assert.deepEqual([agent.backend.api_key_env,agent.media],['VENICE_API_KEY',{aspect_ratio:'16:9'}],'a slash at the end changes nothing');

      // A model typed by hand, without List models: the form asks Venice what it is.
      await edit();await type('model','flux-2');
      agent=await saved();
      assert.deepEqual([agent.backend.model,agent.media],['flux-2',{aspect_ratio:'16:9'}]);
      await edit();await type('model','qwen');
      agent=await saved();
      assert.deepEqual([agent.backend.model,agent.media],['qwen',undefined],'a text model drops them');
      app.exit(0);
    } catch(error){console.error(error);app.exit(1);} });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 40000 });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true }); }
});
