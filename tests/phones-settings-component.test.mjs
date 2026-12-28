import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// Settings → Machines → Phones in Chromium against a fake daemon: the status line and its
// button follow phone connections and the paired list, Advanced shows only
// while on, and revoking the last phone asks once whether to turn them off.
test('Settings → Machines → Phones shows connections, turns them off and on, and asks after the last revoke', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phones-settings-'));
  const shot = process.env.PHONES_SETTINGS_SHOT ?? '';
  const html = `<html><body><div id="test-root" class="settings-column" style="padding:24px;max-width:760px"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {PhonesSettings} from '/src/PhonesSettings.tsx'; import '/src/styles.css';
    const root=createRoot(document.getElementById('test-root'));
    const phone={endpointId:'ab'.repeat(32),label:'iPhone 16 Pro',addedAt:Date.UTC(2026,9,21),lastSeen:Date.now()};
    const f=window.fixture={on:true,devices:[phone],calls:[],customRelay:null,bootRelay:null,relay:{state:'unavailable',error:'DNS lookup failed: no DNS records found for apex-terminal.xyz'},
      mount(){root.render(React.createElement(PhonesSettings,{key:Math.random(),backend}));},
      count(name){return this.calls.filter(c=>c[0]===name).length;}};
    const info=()=>({enabled:f.on,endpoint_id:f.on?'cb414f8b'.repeat(8):null,port:41641,advertise:[],relay:f.bootRelay??f.customRelay??'https://connect.apexdeck.ai/',...(f.customRelay?{custom_relay:f.customRelay}:{}),relay_status:f.on?f.relay:null});
    const backend={
      async call(cmd,args){f.calls.push([cmd,args]);
        if(cmd==='devices_list')return {version:1,devices:f.devices,revoked:[]};
        if(cmd==='devices_revoke'){f.devices=f.devices.filter(d=>d.endpointId!==args.id);return null;}
        if(cmd==='remote_info'){
          if(f.infoFails)throw Error(f.infoFails);
          if(f.holdInfo){f.holdInfo=false;const snapshot=info();return new Promise(resolve=>{f.releaseInfo=()=>{f.releaseInfo=null;resolve(snapshot);};});}
          return info();
        }
        if(cmd==='remote_advertise')throw Error('That advertised address was refused');
        if(cmd==='remote_relay'){f.bootRelay=null;f.customRelay=args.relay||null;return info();}
        if(cmd==='pair_start'){if(!f.on)throw Object.assign(Error('off'),{reason:'not_remote'});return {invitation:'inv'+f.count('pair_start'),link:'apexdeck://pair?p=sample',expires_at:Date.now()+300000};}
        if(cmd==='pair_wait')return new Promise(()=>{});
        if(cmd==='pair_cancel')return null;
        throw Error('unexpected '+cmd);},
      sessionLoad:async()=>({workspaces:[],panes:[]}),
      remoteAccess:{
        get:async()=>{f.calls.push(['get']);return {on:f.on,owned:true};},
        set:async on=>{f.calls.push(['set',on]);if(f.setFails)throw Error(f.setFails);if(f.holdSet){f.holdSet=false;await new Promise(resolve=>{f.releaseSet=()=>{f.releaseSet=null;resolve();};});}f.on=on;return {on,owned:true};}},
      hosts:{},
    };
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'phones-settings-test', configureServer(server) { server.middlewares.use('/__phones_settings_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__phones_settings_test', html)); }); } }] });
  await server.listen();
  const url = `http://localhost:${server.httpServer.address().port}/__phones_settings_test`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict'); const fs=require('node:fs');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:900,height:900,webPreferences:{contextIsolation:true}});
      win.webContents.on('console-message',(_e,...args)=>console.log(...args));
      const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
      const wait=async(fn,what)=>{for(let i=0;i<300;i++){if(await run(fn)) return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out: '+what+' '+JSON.stringify(await run(()=>({calls:window.fixture?.calls,body:document.body.innerText.slice(0,1200)}))));};
      const status=()=>run(()=>document.querySelector('.phones-status-text')?.innerText??'');
      const buttons=()=>run(()=>[...document.querySelectorAll('.phones-status button')].map(b=>b.textContent));
      const click=text=>win.webContents.executeJavaScript('[...document.querySelectorAll("button")].find(b=>b.textContent==='+JSON.stringify(text)+').click()');
      const confirm=text=>win.webContents.executeJavaScript('[...document.querySelectorAll("[role=alertdialog] button")].find(b=>b.textContent==='+JSON.stringify(text)+').click()');
      const snap=async name=>{ if(${JSON.stringify(shot)}){ await new Promise(r=>setTimeout(r,200)); const img=await win.webContents.capturePage(); fs.writeFileSync(${JSON.stringify(shot)}+'-'+name+'.png',img.toPNG()); } };
      try {
        await win.loadURL(${JSON.stringify(url)});
        await wait(()=>window.ready,'page');
        await run(()=>window.fixture.mount());

        // A bound endpoint with no relay must show the full failure outside Advanced.
        await wait(()=>document.querySelector('.phones-advanced'),'Advanced while on');
        assert.doesNotMatch(await status(),/from anywhere/);
        assert.match(await status(),/DNS lookup failed: no DNS records found for apex-terminal.xyz/);
        assert.match(await status(),/same network.*direct.*still work/is);
        assert.equal(await run(()=>document.querySelector('.phones-advanced').open),false,'diagnostics are visible with Advanced closed');

        // A later relay connection updates the same mounted screen without replacing an address draft.
        await run(()=>{
          document.querySelector('.phones-advanced').open=true;
          const input=document.querySelector('[aria-label="Advertised addresses"]');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'unsaved.example:41641');
          input.dispatchEvent(new Event('input',{bubbles:true}));
          window.fixture.relay={state:'connected',error:null};
        });
        await wait(()=>document.querySelector('.phones-status-text')?.innerText.includes('The relay is connected.'),'relay status refreshed without remount');
        assert.equal(await run(()=>document.querySelector('[aria-label="Advertised addresses"]').value),'unsaved.example:41641','polling preserves the unsaved advertised address');
        assert.equal(await run(()=>[...document.querySelectorAll('.remote-addresses button')].find(b=>b.textContent==='Save').disabled),false,'the draft can still be saved');
        await run(()=>{document.querySelector('.phones-advanced').open=false;});

        // On, one phone: the confirmed relay state, Turn off, and a closed Advanced with the endpoint.
        assert.equal(await status(),'Phone connections are on. The relay is connected.');
        assert.deepEqual(await buttons(),['Pair phone','Turn off']);
        assert.equal(await run(()=>document.querySelector('select')),null,'no access-level select on device rows');
        const pairedText = await run(()=>document.querySelector('.paired-devices').innerText);
        assert.match(pairedText,/iPhone 16 Pro/);
        assert.match(pairedText,/Added .*Seen just now/);
        assert.match(pairedText,/Revoke/);
        assert.doesNotMatch(pairedText,/Read only|Chat and approvals|All threads/);
        assert.equal(await run(()=>document.querySelector('.phones-advanced').open),false,'Advanced starts closed');
        assert.match(await run(()=>document.querySelector('.phones-advanced').textContent),/Endpoint ID.*UDP port.*41641.*Advertised addresses.*Relay server/s);
        assert.doesNotMatch(await run(()=>document.body.innerText),/Remote access|Paired devices/);

        // Relay server inside Advanced saves a custom self-hosted URL and resets to default.
        await run(()=>{
          document.querySelector('.phones-advanced').open=true;
          const input=document.querySelector('[aria-label="Relay server"]');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'https://relay.selfhosted.example:8443/');
          input.dispatchEvent(new Event('input',{bubbles:true}));
        });
        await run(()=>[...document.querySelectorAll('.remote-relay button')].find(b=>b.textContent==='Save').click());
        await wait(()=>window.fixture.customRelay==='https://relay.selfhosted.example:8443/','custom relay saved');
        await run(()=>[...document.querySelectorAll('.remote-relay button')].find(b=>b.textContent==='Use default').click());
        await wait(()=>window.fixture.customRelay===null,'custom relay reset to default');
        await run(()=>{document.querySelector('.phones-advanced').open=false;});
        await snap('on');

        // A failed status refresh clears once reading the daemon succeeds again.
        await run(()=>{window.fixture.infoFails='Temporary remote status lookup failure';});
        await wait(()=>document.querySelector('.paired-devices [role=alert]')?.textContent==='Temporary remote status lookup failure','poll failure shown');
        assert.doesNotMatch(await status(),/The relay is connected/,'a failed refresh cannot keep reporting a relay connection');
        await run(()=>{window.fixture.infoFails='';});
        await wait(()=>!document.querySelector('.paired-devices [role=alert]'),'poll failure clears after recovery');

        // Successful polling must not erase a separate advertised-address save failure.
        await run(()=>{document.querySelector('.phones-advanced').open=true;});
        await click('Save');
        await wait(()=>document.querySelector('.paired-devices [role=alert]')?.textContent==='That advertised address was refused','address save failure');
        await run(()=>{window.fixture.relay={state:'connecting',error:null};});
        await wait(()=>document.querySelector('.phones-status-text')?.innerText.includes('relay is connecting'),'poll after save failure');
        assert.equal(await run(()=>document.querySelector('.paired-devices [role=alert]')?.textContent),'That advertised address was refused','status refresh preserves the save failure');
        await run(()=>{window.fixture.relay={state:'connected',error:null};document.querySelector('.phones-advanced').open=false;});
        await wait(()=>document.querySelector('.phones-status-text')?.innerText.includes('The relay is connected.'),'relay connected again');

        // A temporary --remote-relay startup flag labels itself as an override instead of "Default" and offers Use default.
        await run(()=>{window.fixture.bootRelay='https://boot.selfhosted.example/';window.fixture.mount();});
        await wait(()=>document.querySelector('.remote-relay')?.textContent.includes('Active override (https://boot.selfhosted.example/)'),'boot override shown');
        await run(()=>{document.querySelector('.phones-advanced').open=true;});
        const overrideText=await run(()=>document.querySelector('.remote-relay').innerText);
        assert.ok(!overrideText.includes('Default (https://boot.selfhosted.example/)'), overrideText);
        await run(()=>[...document.querySelectorAll('.remote-relay button')].find(b=>b.textContent==='Use default').click());
        await wait(()=>window.fixture.bootRelay===null,'boot relay cleared via Use default');
        await run(()=>{document.querySelector('.phones-advanced').open=false;});

        // An older poll must not change status once a newer turn action has begun.
        await run(()=>{window.fixture.relay={state:'denied',error:'stale relay denial'};window.fixture.holdInfo=true;});
        await wait(()=>typeof window.fixture.releaseInfo==='function','poll request held');
        await run(()=>{window.fixture.relay={state:'connected',error:null};window.fixture.holdSet=true;});
        await click('Turn off');
        await wait(()=>[...document.querySelectorAll('.phones-status button')].some(b=>b.textContent==='Turning off…'),'turn request pending');
        await run(()=>window.fixture.releaseInfo());
        await new Promise(r=>setTimeout(r,60));
        assert.match(await status(),/The relay is connected/,'a stale poll cannot replace status during the newer turn action');
        assert.doesNotMatch(await status(),/stale relay denial/);
        await run(()=>window.fixture.releaseSet());

        // Turn off: live in the daemon, the off-with-phones lines, Turn on, no Advanced.
        await wait(()=>document.querySelector('.phones-status-text')?.innerText.startsWith('Phone connections are off.'),'off line');
        assert.equal(await status(),"Phone connections are off.\\nPaired phones stay saved but can't connect, even on the same Wi‑Fi.");
        assert.deepEqual(await buttons(),['Pair phone','Turn on']);
        assert.equal(await run(()=>document.querySelector('.phones-advanced')),null,'Advanced hides while off');
        assert.equal(await run(()=>window.fixture.count('set')),1);
        await snap('off-with-phones');

        // Turn on again, then revoke the only phone: asked once, Keep on leaves them on.
        await click('Turn on');
        await wait(()=>document.querySelector('.phones-advanced'),'back on');
        await click('Revoke');
        await wait(()=>document.querySelector('[role=alertdialog]'),'revoke dialog');
        await confirm('Revoke');
        await wait(()=>document.querySelector('#confirm-title')?.textContent==='No phones are paired','last-phone question');
        assert.equal(await run(()=>document.querySelector('#confirm-body').textContent),'Turn off phone connections too?');
        assert.deepEqual(await run(()=>[...document.querySelectorAll('[role=alertdialog] button')].map(b=>b.textContent)),['Keep on','Turn off']);
        await snap('last-revoke');
        await confirm('Keep on');
        await wait(()=>!document.querySelector('[role=alertdialog]'),'question closed');
        assert.equal(await run(()=>window.fixture.on),true,'Keep on leaves connections on');
        assert.equal(await run(()=>window.fixture.count('set')),2,'Keep on calls nothing');

        // Re-mount with one phone and revoke it again; Turn off this time.
        await run(()=>{window.fixture.devices=[{endpointId:'cd'.repeat(32),label:'iPhone 13',addedAt:Date.UTC(2026,9,1),lastSeen:null}];window.fixture.mount();});
        await wait(()=>document.body.innerText.includes('iPhone 13'),'second phone');
        await click('Revoke');
        await wait(()=>document.querySelector('[role=alertdialog]'),'revoke dialog 2');
        await confirm('Revoke');
        await wait(()=>document.querySelector('#confirm-title')?.textContent==='No phones are paired','question 2');
        await confirm('Turn off');
        await wait(()=>window.fixture.on===false,'turned off');
        await wait(()=>document.querySelector('.phones-status-text')?.innerText==='Phone connections are off. Pairing turns them on.','off, none');
        assert.deepEqual(await buttons(),['Pair phone'],'off with no phones: Pair phone turns them on, no button');
        assert.match(await run(()=>document.body.innerText),/No phones yet/);
        await snap('off-none');

        // Revoking while connections are off never asks.
        await run(()=>{window.fixture.devices=[{endpointId:'ef'.repeat(32),label:'iPad',addedAt:Date.UTC(2026,9,2),lastSeen:null}];window.fixture.mount();});
        await wait(()=>document.body.innerText.includes('iPad'),'third phone');
        await click('Revoke');
        await wait(()=>document.querySelector('[role=alertdialog]'),'revoke dialog 3');
        await confirm('Revoke');
        await wait(()=>document.body.innerText.includes('No phones yet'),'revoked while off');
        await new Promise(r=>setTimeout(r,60));
        assert.equal(await run(()=>document.querySelector('[role=alertdialog]')),null,'no question while off');

        // Pair phone while off: the sheet turns connections on, says so, and shows the code.
        await click('Pair phone');
        await wait(()=>document.querySelector('.pair-qr svg'),'QR after turning on');
        assert.equal(await run(()=>window.fixture.on),true,'pairing turned connections on');
        assert.ok((await run(()=>document.querySelector('.pair-sheet').innerText)).includes('Turned on phone connections so your phone can reach this '+(process.platform==='win32'?'PC':'Mac')+'. Nothing was restarted.'));
        assert.equal(await run(()=>window.fixture.count('pair_start')),1);
        await snap('pair-turned-on');
        await click('Cancel');
        await wait(()=>!document.querySelector('.pair-sheet'),'sheet closed');
        assert.equal(await run(()=>window.fixture.count('pair_cancel')),1,'closing cancels the code');

        // Off again, and turning on fails: the daemon's reason, no code, Try again.
        await run(()=>{window.fixture.on=false;window.fixture.setFails='UDP port 41641 is in use by another app';window.fixture.mount();});
        await wait(()=>document.querySelector('.phones-status-text')?.innerText.startsWith('Phone connections are off.'),'off before failing pair');
        await click('Pair phone');
        await wait(()=>document.querySelector('.pair-sheet [role=alert]'),'turn-on failure');
        assert.equal(await run(()=>document.querySelector('.pair-sheet [role=alert]').textContent),"Couldn't turn on phone connections: UDP port 41641 is in use by another app. Nothing else changed.");
        assert.equal(await run(()=>document.querySelector('.pair-qr')),null,'no code while connections are off');
        assert.equal(await run(()=>window.fixture.count('pair_start')),1,'no new invitation was asked for');
        assert.equal(await run(()=>[...document.querySelectorAll('.pair-sheet button')].some(b=>b.textContent==='Try again')),true);
        await snap('pair-turn-on-failed');

        // Try again once the port is free: on, said so, code shown.
        await run(()=>{window.fixture.setFails='';});
        await click('Try again');
        await wait(()=>document.querySelector('.pair-qr svg'),'QR after Try again');
        assert.equal(await run(()=>window.fixture.on),true);
        assert.match(await run(()=>document.querySelector('.pair-sheet').innerText),/Turned on phone connections/);
        assert.equal(await run(()=>window.fixture.count('pair_start')),2);
        await click('Cancel');

        // Another local client can turn the daemon off; polling updates the switch without remounting.
        await wait(()=>!document.querySelector('.pair-sheet'),'final sheet closed');
        await run(()=>{window.fixture.on=false;});
        await wait(()=>document.querySelector('.phones-status-text')?.innerText==='Phone connections are off. Pairing turns them on.','external daemon off reflected');
        assert.equal(await run(()=>document.querySelector('.phones-advanced')),null,'Advanced hides after the daemon is turned off elsewhere');
        const infoCallsWhileOff=await run(()=>window.fixture.count('remote_info'));
        await new Promise(r=>setTimeout(r,3200));
        assert.equal(await run(()=>window.fixture.count('remote_info')),infoCallsWhileOff,'polling stops while connections are off');

        console.log('Phones settings Chromium checks passed'); app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
