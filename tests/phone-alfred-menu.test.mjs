import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('phone chat keeps the name centered and the call reachable without a Tasks entry or command cards', {timeout:120000}, async () => {
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'phone-alfred-menu-'));
  const html=`<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div><script type="module">
    import React from 'react';import {createRoot} from 'react-dom/client';
    import '/src/styles.css';import '/src/assistant-workspace.css';import {ApexAgentAll} from '/src/ApexAgentAll.tsx';import '/src/phone/phone.css';
    const now=Date.now();
    const f=window.fixture={phone:true,calls:[]};
    const personal={name:'Alfred',hostName:'Mac',offline:false,cancelSchedule:async()=>{},
      assistant:{id:'a',name:'Alfred',hostId:'mac',revision:1,allowedFolders:[],tasks:[],rules:[],
        schedules:[{id:'s1',goal:'Run the tests',status:'active',dailyAt:'08:00',nextAt:now+3600000},{id:'s2',goal:'Old',status:'cancelled'}],
        costs:[{at:now,purpose:'reply',kind:'text',source:'reported',micros:101100,bytesOut:2048,endpoint:'https://api.anthropic.com/v1/messages'},
               {at:now-1000,purpose:'reply',kind:'text',source:'unknown',bytesOut:10,endpoint:'https://l1.example.ts.net:9443/v1'},
               {at:now-2000,purpose:'helper',kind:'text',source:'unknown',bytesOut:10,endpoint:'https://l1.example.ts.net:9443/v1'}],
        messages:[{id:'m1',role:'assistant',kind:'message',at:now,text:'Hello'}]},
      send:async()=>{},decide:async()=>{},cancel:async()=>{}};
    const root=createRoot(document.getElementById('root'));
    f.render=()=>root.render(React.createElement('div',{className:f.phone?'ph-app':f.embedded?'assistant-workspace':''},React.createElement('div',{className:'apex-agent-backdrop'},React.createElement(ApexAgentAll,{embedded:f.embedded,phone:f.phone,phoneTab:f.phone,onAlfredThread:id=>f.calls.push(['open',id]),draftKey:'menu-test',workspaces:[{id:'w',name:'Proj',path:'/p'}],monitors:[],personal,
      onReply:async()=>{},onMutate:async()=>{},onSetUp(){},onClose(){}}))));
    f.job=(revision=1,deleted=false)=>{
      const work={taskId:'job',sourceEventId:'request',revision,status:'done',canStop:false,canRemove:!deleted,executionThreadId:'worker',deleted};
      personal.ref={hostId:'mac',assistantId:'a'};
      personal.manageChatWork=async(action,current)=>{f.calls.push([action,current.revision]);f.job(current.revision+1,action==='delete')};
      personal.workQuestion=undefined;
      personal.assistant={...personal.assistant,delegatedWork:[work],messages:[{id:'history',role:'assistant',kind:'chat',at:now+1,text:'An earlier message. '.repeat(310)},{id:'source',eventId:'request',role:'human',kind:'chat',text:'Study the sample',at:now+2}]};
      f.render();
    };
    f.ask=()=>{
      const text='May I read “invoice3.txt” on your Mac?'+String.fromCharCode(10)+'[literal](https://example.invalid) '+ 'x'.repeat(420);
      f.question=text;
      personal.canAnswerWork=true;
      personal.workQuestion={messageId:'request',text,replaces:[]};
      personal.assistant={...personal.assistant,messages:[...personal.assistant.messages,{id:'request',role:'system',kind:'approval',at:now+1,text:'internal question'}]};
      f.render();
    };
    f.render();
  </script></body></html>`;
  const server=await createServer({cacheDir:path.join(temp,'cache'),logLevel:'error',server:{port:0},plugins:[{name:'alfred-menu-fixture',configureServer(server){server.middlewares.use('/alfred-menu',async(_req,res)=>{res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml('/alfred-menu',html));});}}]});
  try {
    await server.listen();
    const main=path.join(temp,'main.cjs');
    fs.writeFileSync(main,`
      const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{try{
        const win=new BrowserWindow({show:false,width:320,height:640,webPreferences:{backgroundThrottling:false}});
        const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
        const wait=async fn=>{for(let i=0;i<400;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+fn);};
        await win.loadURL('http://localhost:${server.httpServer.address().port}/alfred-menu');
        await wait(()=>!!document.querySelector('.alfred-dot-header h1'));
        await run(()=>window.fixture.ask());
        await wait(()=>!!document.querySelector('[data-message-id="request"]'));
        const result=await run(()=>{
          const header=document.querySelector('.alfred-dot-header');
          const call=header.querySelector('button.alfred-dot-call');
          const box=header.getBoundingClientRect(), name=header.querySelector('h1').getBoundingClientRect();
          const row=document.querySelector('[data-message-id="request"]');
          const paragraph=row.querySelector('p');
          return {
            centered:Math.abs((name.left+name.right)-(box.left+box.right))<=2,
            menu:!!header.querySelector('summary,[role="menuitem"],.alfred-dot-menu-dot'),
            callable:call.getAttribute('aria-label')==='Call Alfred'&&!call.disabled&&call.getBoundingClientRect().right<=innerWidth,
            overflow:paragraph.scrollWidth>paragraph.clientWidth+1||paragraph.getBoundingClientRect().right>innerWidth,
            literal:paragraph.textContent===window.fixture.question,
            controls:!!row.querySelector('button,details,a,form'),
            work:document.body.innerText.includes('Run the tests')||document.body.innerText.includes('internal question'),
          };
        });
        assert.deepEqual(result,{centered:true,menu:false,callable:true,overflow:false,literal:true,controls:false,work:false});
        async function checkWork(){
          await run(()=>{fixture.calls=[];fixture.job()});
          await wait(()=>!!document.querySelector('[data-message-id="source"] .action-disclosure'));
          const open=async()=>{
            await run(()=>{
              const button=document.querySelector('[data-message-id="source"] .action-disclosure');
              button.scrollIntoView({block:'nearest'});
              button.click();
            });
            await wait(()=>!!document.querySelector('.alfred-message-work'));
          };
          const remove=()=>run(()=>[...document.querySelectorAll('.alfred-message-work button')].find(b=>b.innerText.includes('Remove from Alfred')).click());
          const bounds=()=>run(()=>{
            const box=document.querySelector('.alfred-message-work').getBoundingClientRect();
            const composer=document.querySelector('textarea')?.getBoundingClientRect();
            return [box.left>=0,box.right<=innerWidth+1,box.top>=0,box.bottom<=Math.min(innerHeight,composer?.top||innerHeight)+1];
          });
          assert.equal(await run(()=>!!document.querySelector('.alfred-message-work')),false);
          await open();
          assert.deepEqual(await bounds(),[true,true,true,true]);
          await run(()=>document.querySelector('.alfred-message-work button').click());
          await wait(()=>fixture.calls.length===1);
          assert.deepEqual(await run(()=>fixture.calls),[['open','worker']]);
          await open();
          await remove();
          await wait(()=>!!document.querySelector('.alfred-message-work .danger-text'));
          assert.deepEqual(await bounds(),[true,true,true,true]);
          await run(()=>fixture.job(2));
          await wait(()=>!document.querySelector('.alfred-message-work .danger-text'));
          assert.equal(await run(()=>fixture.calls.length),1);
          await remove();
          await wait(()=>!!document.querySelector('.alfred-message-work .danger-text'));
          await run(()=>document.querySelector('.alfred-message-work .danger-text').click());
          await wait(()=>fixture.calls.length===2);
          await open();
          assert.equal(await run(()=>document.querySelector('.alfred-message-work button').innerText),'Restore to Alfred');
          await run(()=>document.querySelector('.alfred-message-work button').click());
          await wait(()=>fixture.calls.length===3);
          assert.deepEqual(await run(()=>fixture.calls),[['open','worker'],['delete',2],['restore',3]]);
        }
        await checkWork();
        await run(()=>{window.fixture.phone=false;window.fixture.render()});
        await wait(()=>!!document.querySelector('.apex-agent-head'));
        const desktop=await run(()=>[...document.querySelectorAll('.apex-agent-head [role="menuitem"]')].map(b=>b.textContent));
        assert.deepEqual(desktop,['Memory','Assistant settings']);
        win.setSize(1100,800);
        await run(()=>{fixture.embedded=true;fixture.render()});
        await checkWork();
        win.destroy();app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result=await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  }finally{await server.close();fs.rmSync(temp,{recursive:true,force:true});}
});
