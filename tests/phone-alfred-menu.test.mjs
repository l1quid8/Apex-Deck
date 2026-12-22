import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('phone Alfred ☰ has four items, the shared Tasks count and dot, and phone screens instead of the desktop panel', {timeout:120000}, async () => {
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'phone-alfred-menu-'));
  const html=`<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div><script type="module">
    import React from 'react';import {createRoot} from 'react-dom/client';
    import '/src/styles.css';import {ApexAgentAll} from '/src/ApexAgentAll.tsx';import '/src/phone/phone.css';
    const now=Date.now();
    const f=window.fixture={opened:0,count:2,phone:true};
    const personal={name:'Alfred',hostName:'Mac',offline:false,cancelSchedule:async()=>{},
      assistant:{id:'a',name:'Alfred',hostId:'mac',revision:1,allowedFolders:[],tasks:[],rules:[],
        schedules:[{id:'s1',goal:'Run the tests',status:'active',dailyAt:'08:00',nextAt:now+3600000},{id:'s2',goal:'Old',status:'cancelled'}],
        costs:[{at:now,purpose:'reply',kind:'text',source:'reported',micros:101100,bytesOut:2048,endpoint:'https://api.anthropic.com/v1/messages'},
               {at:now-1000,purpose:'reply',kind:'text',source:'unknown',bytesOut:10,endpoint:'https://l1.example.ts.net:9443/v1'},
               {at:now-2000,purpose:'helper',kind:'text',source:'unknown',bytesOut:10,endpoint:'https://l1.example.ts.net:9443/v1'}],
        messages:[{id:'m1',role:'assistant',kind:'message',at:now,text:'Hello'}]},
      send:async()=>{},decide:async()=>{},cancel:async()=>{}};
    const root=createRoot(document.getElementById('root'));
    f.render=()=>root.render(React.createElement('div',{className:f.phone?'ph-app':''},React.createElement('div',{className:'apex-agent-backdrop'},React.createElement(ApexAgentAll,{phone:f.phone,phoneTab:f.phone,draftKey:'menu-test',workspaces:[{id:'w',name:'Proj',path:'/p'}],monitors:[],personal,
      phoneTasks:f.phone?{count:f.count,onOpen:()=>{f.opened++;}}:undefined,onReply:async()=>{},onMutate:async()=>{},onSetUp(){},onClose(){}}))));
    f.render();
  </script></body></html>`;
  const server=await createServer({cacheDir:path.join(temp,'cache'),logLevel:'error',server:{port:0},plugins:[{name:'alfred-menu-fixture',configureServer(server){server.middlewares.use('/alfred-menu',async(_req,res)=>{res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml('/alfred-menu',html));});}}]});
  try {
    await server.listen();
    const main=path.join(temp,'main.cjs');
    fs.writeFileSync(main,`
      const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{try{
        const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{backgroundThrottling:false}});
        const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
        const wait=async fn=>{for(let i=0;i<400;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+fn);};
        await win.loadURL('http://localhost:${server.httpServer.address().port}/alfred-menu');
        await wait(()=>!!document.querySelector('.alfred-dot-header summary'));
        assert.equal(await run(()=>!!document.querySelector('.alfred-dot-menu-dot')),true,'dot shows before the menu opens');
        assert.match(await run(()=>document.querySelector('.alfred-dot-header summary').getAttribute('aria-label')),/2 tasks waiting for you/);
        await run(()=>document.querySelector('.alfred-dot-header summary').click());
        const items=await run(()=>[...document.querySelectorAll('.alfred-dot-header [role="menuitem"]')].map(b=>b.querySelector('span').textContent));
        assert.deepEqual(items,['Tasks','Notifications','Scheduled','Costs']);
        assert.equal(await run(()=>document.querySelector('.alfred-dot-header [role="menuitem"] small.is-attention').textContent),'2 waiting for you');
        assert.equal(await run(()=>[...document.querySelectorAll('.alfred-dot-header [role="menuitem"]')].find(b=>b.textContent.startsWith('Scheduled')).querySelector('small').textContent),'1');
        await run(()=>document.querySelector('.alfred-dot-header [role="menuitem"]').click());
        await wait(()=>window.fixture.opened===1);
        assert.equal(await run(()=>document.querySelector('[data-alfred-view]').dataset.alfredView),'chat','☰ Tasks opens the shared list, not the in-chat view');

        await run(()=>document.querySelector('.alfred-dot-header summary').click());
        await run(()=>[...document.querySelectorAll('.alfred-dot-header [role="menuitem"]')].find(b=>b.textContent.startsWith('Scheduled')).click());
        await wait(()=>!!document.querySelector('.alfred-panel-screen[open]'));
        assert.equal(await run(()=>document.querySelectorAll('.apex-agent-panels-sheet,.personal-panels-tabs,.personal-panels-close').length),0,'no desktop panel on the phone');
        assert.equal(await run(()=>document.querySelector('.alfred-panel-screen h1').textContent),'Scheduled');
        assert.match(await run(()=>document.querySelector('.alfred-panel-screen').textContent),/Run the tests/);
        assert.ok(await run(()=>[...document.querySelectorAll('.alfred-panel-screen button')].some(b=>b.textContent==='Cancel schedule')));
        await run(()=>document.querySelector('.alfred-panel-screen .alfred-memory-back').click());
        await wait(()=>!document.querySelector('.alfred-panel-screen'));

        await run(()=>document.querySelector('.alfred-dot-header summary').click());
        await run(()=>[...document.querySelectorAll('.alfred-dot-header [role="menuitem"]')].find(b=>b.textContent.startsWith('Costs')).click());
        await wait(()=>!!document.querySelector('.alfred-panel-screen[data-section="costs"]'));
        const costs=await run(()=>document.querySelector('.alfred-panel-screen').textContent);
        assert.match(costs,/Anthropic/);
        assert.match(costs,/2 replies, cost not reported/);
        assert.doesNotMatch(costs,/api\\.anthropic\\.com|unknown/);
        assert.ok(await run(()=>document.documentElement.scrollWidth<=innerWidth));
        await run(()=>document.querySelector('.alfred-panel-screen .alfred-memory-back').click());
        await wait(()=>!document.querySelector('.alfred-panel-screen'));

        await run(()=>{window.fixture.count=0;window.fixture.render()});
        await wait(()=>!document.querySelector('.alfred-dot-menu-dot'));

        await run(()=>{window.fixture.phone=false;window.fixture.render()});
        await win.setContentSize(1100,850);
        await wait(()=>!!document.querySelector('.apex-agent-head .apex-agent-more'));
        const desktop=await run(()=>[...document.querySelectorAll('.apex-agent-head .apex-agent-more [role="menuitem"]')].map(b=>b.textContent));
        for(const label of ['Activity','Scheduled','Memory','Rules','Assistant settings','Costs','Connections','Watch Proj…'])assert.ok(desktop.includes(label),label+' stays on the desktop menu: '+JSON.stringify(desktop));
        win.destroy();app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result=await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  }finally{await server.close();fs.rmSync(temp,{recursive:true,force:true});}
});
