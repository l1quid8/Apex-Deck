import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The host reports platform: windows or macos. Skip prompts works on both, so the
// choice shows either way; only the Mac permission rows, cursor indicator and away
// mode stay Mac-only. Older hosts send no platform and keep today's Mac settings.
test('Unified Computer Use settings follow the host platform on desktop and phone', { timeout: 180000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'computer-use-platform-'));
  const html = `<html><body><div id="root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {ComputerUseSettings} from '/src/ComputerUseSettings.tsx';
    import {PhoneComputerUseScreen, PhoneAppPermissionsScreen} from '/src/phone/ComputerUseSettings.tsx';
    const root=createRoot(document.getElementById('root'));
    const statusFor=(platform)=>{const s={available:true,enabled:true,skipAppPrompts:true,appPromptsWarning:null,accessibilityTrusted:true,listenEventAccess:true,screenCaptureAccess:true,
      awayMode:{enabled:false,holding:false,shielded:false,shieldDelaySeconds:300}};if(platform)s.platform=platform;return s;};
    window.calls=[];
    function Sheet({title,children}){return React.createElement('div',{role:'dialog','aria-label':title},children);}
    window.mount=(screen,platform)=>{
      window.calls=[];
      // The fake host keeps the setting it is told, so the screen really re-renders.
      let status=statusFor(platform);
      const backend={demo:false,async call(cmd,args){
        if(cmd!=='computer_status')window.calls.push([cmd,args]);
        if(cmd==='computer_set_app_prompts')status={...status,skipAppPrompts:args.skip};
        return status;}};
      const host={machine:{id:'local',name:'Desk',kind:'mac'},connection:{get:()=>({status:{kind:'connected'}}),subscribe:()=>()=>{}},backend};
      const draw=()=>{const common={machineName:'Desk',host,online:true,status,onStatus(next){status=next;draw();},onRefresh:async()=>status};
        const el=screen==='desktop'?React.createElement(ComputerUseSettings,{backend})
          :screen==='phone'?React.createElement(PhoneComputerUseScreen,{...common,onOpenAppPermissions(){}})
          :React.createElement(PhoneAppPermissionsScreen,{...common,Sheet});
        root.render(React.createElement(React.Fragment,{key:Math.random()},el));};
      draw();
    };
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error', plugins: [{ name: 'computer-use-platform-test', configureServer(server) { server.middlewares.use('/__ucu_platform_test', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__ucu_platform_test', html)); }); } }] });
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/__ucu_platform_test`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{const win=new BrowserWindow({show:false,webPreferences:{nodeIntegration:false,contextIsolation:true,backgroundThrottling:false}});
      win.webContents.on('console-message',(_event,_level,message)=>console.log(message));
      const run=(fn,arg)=>win.webContents.executeJavaScript('('+fn.toString()+')('+JSON.stringify(arg??null)+')');
      const wait=async(fn,label)=>{for(let i=0;i<200;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,30));}throw Error('Timed out: '+label+'\\n'+await run(()=>document.body.innerText));};
      const view=()=>run(()=>{const group=document.querySelector('[role=group][aria-label="App permissions"]');const buttons=[...(group?.querySelectorAll('button')??[])];
        return {choices:buttons.map(b=>(b.querySelector('strong')??b).textContent.trim()),pressed:buttons.filter(b=>b.getAttribute('aria-pressed')==='true').map(b=>(b.querySelector('strong')??b).textContent.trim()),text:document.body.innerText};});
      const ASK='Ask for each app',SKIP='Skip prompts for Full-access agents';
      try{await win.loadURL(${JSON.stringify(url)});
        await wait(()=>window.ready,'page load');

        // Desktop, Windows host: the same Ask/Skip choice, without the Mac-only rows.
        await run(()=>window.mount('desktop','windows'));
        await wait(()=>document.querySelector('[role=group][aria-label="App permissions"] button:not(:disabled)'),'desktop Windows status loaded');
        let v=await view();
        assert.deepEqual(v.choices,[ASK,SKIP],'Ask and Skip both show on Windows');
        assert.deepEqual(v.pressed,[SKIP]);
        assert.match(v.text,/Let supported agents use Windows apps\\. Full-access agents skip app prompts/);
        assert.match(v.text,/App permissions/);assert.match(v.text,/controlling a Windows app/);
        assert.doesNotMatch(v.text,/Mac|macOS/,'no Mac wording on Windows');
        assert.doesNotMatch(v.text,/Accessibility|Input Monitoring|Screen Recording/,'no macOS privacy rows');
        assert.doesNotMatch(v.text,/Cursor indicator|Cursor style|Custom PNG cursor/,'no cursor indicator');
        assert.doesNotMatch(v.text,/Keep working while/,'no away mode');
        assert.match(v.text,/Models and screenshots/);
        assert.equal(await run(()=>document.querySelector('input[aria-label="Enable Unified Computer Use"]').disabled),false,'Enable still works on Windows');

        // Desktop, macOS host and an older host without platform: today's Mac settings.
        for(const platform of ['macos',null]){
          await run((p)=>window.mount('desktop',p??undefined),platform);
          // The default Mac controls render disabled before computer_status resolves.
          await wait(()=>document.querySelector('[role=group][aria-label="App permissions"] button:not(:disabled)'),'desktop Mac status loaded '+platform);
          v=await view();
          assert.deepEqual(v.choices,[ASK,SKIP],String(platform));assert.deepEqual(v.pressed,[SKIP]);
          assert.match(v.text,/Mac apps/);assert.match(v.text,/Mac permissions/);assert.match(v.text,/Screen Recording/);
          assert.match(v.text,/Cursor indicator/);assert.match(v.text,/Keep working while/);
          assert.doesNotMatch(v.text,/Windows/);
        }

        // Phone Unified Computer Use screen.
        await run(()=>window.mount('phone','windows'));
        await wait(()=>document.body.innerText.includes('Windows apps'),'phone Windows copy');
        v=await view();
        assert.doesNotMatch(v.text,/Mac/);assert.match(v.text,/Windows apps\\. Full-access agents skip app prompts/);
        for(const platform of ['macos',null]){
          await run((p)=>window.mount('phone',p??undefined),platform);
          await wait(()=>document.body.innerText.includes('Mac apps'),'phone Mac copy '+platform);
          assert.match((await view()).text,/Full-access agents skip app prompts\\./);
        }

        // Phone App permissions screen.
        await run(()=>window.mount('policy','windows'));
        await wait(()=>document.body.innerText.includes('using Windows apps'),'phone Windows policy');
        v=await view();
        assert.deepEqual(v.choices,[ASK,SKIP],'Skip is offered on Windows too');assert.deepEqual(v.pressed,[SKIP]);
        assert.doesNotMatch(v.text,/Mac/);
        // Ask takes effect at once; Skip opens the same confirmation sheet on Windows.
        await run(()=>{[...document.querySelectorAll('[role=group][aria-label="App permissions"] button')][0].click();});
        await wait(()=>window.calls.length>0,'Ask sent no change');
        assert.deepEqual(await run(()=>window.calls),[["computer_set_app_prompts",{skip:false}]]);
        assert.equal(await run(()=>!!document.querySelector('[role=dialog]')),false,'Ask needs no sheet');
        await run(()=>{[...document.querySelectorAll('[role=group][aria-label="App permissions"] button')][1].click();});
        await wait(()=>!!document.querySelector('[role=dialog]'),'Windows confirmation sheet');
        const sheet=await run(()=>document.querySelector('[role=dialog]').innerText);
        assert.match(sheet,/Windows apps without asking first/);
        assert.match(sheet,/Password fields it recognizes stay off limits, but sign-in windows and security apps don.t/);
        assert.doesNotMatch(sheet,/System Settings|Keychain/,'no Mac-only protected apps on Windows');
        for(const platform of ['macos',null]){
          await run((p)=>window.mount('policy',p??undefined),platform);
          await wait(()=>document.body.innerText.includes('Mac apps'),'phone Mac policy '+platform);
          v=await view();assert.deepEqual(v.choices,[ASK,SKIP]);assert.deepEqual(v.pressed,[SKIP]);
        }
        assert.deepEqual(await run(()=>window.calls),[],'rendering sends no changes');
        console.log('COMPUTER_USE_PLATFORM_OK');win.destroy();app.exit(0);
      }catch(e){console.error(e.stack);win.destroy();app.exit(1);}});
  `);
  try { const result = await runElectronScenario(electron, main, temp, { timeoutMs: 60000 }); assert.equal(result.code, 0, result.output); assert.match(result.output, /COMPUTER_USE_PLATFORM_OK/); }
  finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true }); }
});
