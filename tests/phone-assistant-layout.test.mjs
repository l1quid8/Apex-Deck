import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('phone assistant fits narrow and keyboard viewports with reachable message actions and one send', {timeout:120000}, async () => {
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'phone-assistant-layout-'));
  const html=`<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div><script type="module">
    import React from 'react';import {createRoot} from 'react-dom/client';import {flushSync} from 'react-dom';
    import {setAssistantComposerField} from '/src/assistantComposerDrafts.ts';import '/src/styles.css';import '/src/glass-theme.css';import '/src/clay-theme.css';import '/src/thinkingGlyph.css';import '/src/assistant-workspace.css';import {ApexAgentAll} from '/src/ApexAgentAll.tsx';import '/src/phone/phone.css';import '/src/phone/phone-themes.css';import {applyAppearance,BUILTIN_SKINS} from '/src/themes.ts';
    const f=window.fixture={sent:[],reactions:[],stopped:[],phone:true,flushSync};f.setPlan=()=>setAssistantComposerField('layout-test','planOn',true);
    const personal={name:'Alfred',hostName:'MacBook Pro with a long destination name',offline:false,
      assistant:{id:'a',name:'Alfred',hostId:'mac',revision:1,allowedFolders:[],tasks:[],messages:[
        {id:'m1',role:'human',kind:'message',at:Date.now()-60000,text:'Check these changes for me.'},
        {id:'m2',role:'assistant',kind:'message',at:Date.now(),text:'I’ll check the changes and let you know what needs attention.\\n\\n## Next steps\\n\\n1. Review the proposed changes.\\n2. Check the tests before merging.\\n3. Report the result clearly.'}]},
      cancelReply:async id=>{f.stopped.push(id)},send:async text=>{f.sent.push(text)},decide:async()=>{},cancel:async()=>{}};
    f.personal=personal;
    const listeners=new Set();
    f.backend={onAssistantStream:async fn=>{listeners.add(fn);return ()=>listeners.delete(fn)}};
    f.stream=text=>listeners.forEach(fn=>fn({assistantId:'a',eventId:'desktop-active',kind:'text',text}));
    f.type=value=>{
      const input=document.querySelector('textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,value);
      input.setSelectionRange(value.length,value.length);
      input.dispatchEvent(new Event('input',{bubbles:true}));
    };
    f.setTranscript=(messages,events,offline=false)=>{
      personal.assistant={...personal.assistant,messages,events};
      personal.offline=offline;
      f.render();
    };
    const root=createRoot(document.getElementById('root'));
    f.render=()=>root.render(React.createElement('div',{className:f.phone?'ph-app':f.embedded?'assistant-workspace':''},React.createElement('div',{className:'apex-agent-backdrop'},React.createElement(ApexAgentAll,{phoneAssistantBackend:f.online?f.backend:undefined,voiceBackend:f.embedded?f.backend:undefined,embedded:f.embedded,phone:f.phone,phoneTab:f.phoneTab,focusTask:f.focusTask,key:f.instance,clearedAt:f.clearedAt,draftKey:'layout-test',taskContext:f.taskContext,workspaces:[],monitors:[],personal,onReply:async()=>{},onMutate:async()=>{},onSetUp(){},onClose(){},onReact:async(...args)=>f.reactions.push(args),saveAttachment:async(_lane,name)=>'/attachments/'+name}))));
    // Every look, in dark and light, with its own accent and with bright, dark and red ones: how readable is text in a bubble?
    f.bubbleContrast=()=>{
      const pen=Object.assign(document.createElement('canvas'),{width:1,height:1}).getContext('2d',{willReadFrequently:true});
      const paint=(...layers)=>{pen.clearRect(0,0,1,1);for(const color of layers){pen.fillStyle=color;pen.fillRect(0,0,1,1);}return [...pen.getImageData(0,0,1,1).data].slice(0,3);};
      const luminance=rgb=>{const [r,g,b]=rgb.map(v=>{const s=v/255;return s<=.04045?s/12.92:((s+.055)/1.055)**2.4;});return .2126*r+.7152*g+.0722*b;};
      const ratio=(a,b)=>{const [x,y]=[luminance(a),luminance(b)].sort((m,n)=>n-m);return (x+.05)/(y+.05);};
      const html=document.documentElement,looks=[...BUILTIN_SKINS,{name:'Liquid, flat',appearance:{...BUILTIN_SKINS.find(s=>s.id==='tide').appearance,flat:true}}],seen=[];
      for(const {name,appearance} of looks)for(const light of [false,true])for(const accentColor of [undefined,'#ffe14d','#1b2a6b','#ff3344'])for(const solid of [false,true]){
        const undo=applyAppearance(html,{...appearance,light,...(accentColor?{accentColor}:{})});
        html.toggleAttribute('data-phone-solid',solid);
        const page=getComputedStyle(document.querySelector('.ph-app')).getPropertyValue('--bg').trim();
        for(const who of ['human','assistant']){
          const bubble=document.querySelector('.apex-agent-dot .ph-msg.'+who),fill=getComputedStyle(bubble);
          const fills=fill.backgroundImage==='none'?[fill.backgroundColor]:fill.backgroundImage.match(/rgba?\\([^)]*\\)/g);
          for(const text of bubble.querySelectorAll('p,small'))for(const color of fills)
            seen.push({look:[name,light?'light':'dark',accentColor??'own accent',solid?'solid':'clear',who,text.tagName].join(' '),
              ratio:ratio(paint(page,color,getComputedStyle(text).color),paint(page,color))});
        }
        undo();html.removeAttribute('data-phone-solid');
      }
      return seen;
    };
    f.render();
  </script></body></html>`;
  const server=await createServer({cacheDir:path.join(temp,'cache'),logLevel:'error',server:{port:0},plugins:[{name:'assistant-layout-fixture',configureServer(server){server.middlewares.use('/assistant-layout',async(_req,res)=>{res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml('/assistant-layout',html));});}}]});
  try {
    await server.listen();
    const main=path.join(temp,'main.cjs');
    fs.writeFileSync(main,`
      const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');const fs=require('node:fs');
      app.whenReady().then(async()=>{try{
        const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{backgroundThrottling:false}});
        const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
        const wait=async fn=>{for(let i=0;i<400;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+fn);};
        const resize=async(width,height)=>{
          win.setContentSize(width,height);
          for(let i=0;i<400;i++){
            const size=await run(()=>[innerWidth,innerHeight]);
            if(size[0]===width&&size[1]===height){
              await run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
              return;
            }
            await new Promise(r=>setTimeout(r,25));
          }
          throw Error('Viewport did not resize to '+width+'x'+height);
        };
        await win.loadURL('http://localhost:${server.httpServer.address().port}/assistant-layout');
        await wait(()=>!!document.querySelector('.ph-call-mic'));
        const geometry=()=>{
          const nodes=[...document.querySelectorAll('.ph-compose-row,.ph-input,textarea,.tldr-pill,.ph-call-mic,.assistant-phone-send,.compact-actions,.message-menu')].filter(e=>e.getClientRects().length);
          return nodes.map(e=>({name:e.className,left:e.getBoundingClientRect().left,right:e.getBoundingClientRect().right,width:e.getBoundingClientRect().width}));
        };
        for(const [width,height] of [[320,640],[393,852],[430,932],[393,430]]){
          await resize(width,height);
          for(const r of await run(geometry)){assert.ok(r.left>=-1&&r.right<=width+1,JSON.stringify({width,r}));}
          const box=await run(()=>{const r=document.querySelector('.apex-agent-all-composer').getBoundingClientRect();return {bottom:r.bottom,height:r.height}});
          assert.ok(box.bottom<=height+1,JSON.stringify(box));assert.ok(box.height<=65,JSON.stringify(box));
        }
        assert.equal(await run(()=>document.querySelectorAll('.apex-agent-all-composer button[type=submit]').length),0);
        assert.equal(await run(()=>document.querySelectorAll('.apex-agent-all-composer .ph-call-mic').length),1);
        assert.equal(await run(()=>document.querySelector('.ph-input').contains(document.querySelector('.composer-plus'))),false,'plus stays outside the pill as in Threads');
        assert.equal(await run(()=>document.querySelector('.apex-agent-all-compose-row').getClientRects().length),0,'single personal destination needs no duplicate footer');
        await run(()=>document.querySelector('.ph-call-mic').click());
        await wait(()=>!!document.querySelector('.personal-call[role="dialog"]'));
        assert.equal(await run(()=>window.fixture.sent.length),0,'opening voice does not submit');
        await run(()=>[...document.querySelectorAll('.personal-call button')].find(b=>b.textContent==='End call').click());
        await wait(()=>!document.querySelector('.personal-call'));
        await run(()=>{window.fixture.personal.offline=true;window.fixture.render()});
        await wait(()=>document.querySelector('.ph-call-mic').disabled);
        await run(()=>{window.fixture.personal.offline=false;window.fixture.render()});
        await wait(()=>!document.querySelector('.ph-call-mic').disabled);
        assert.equal(await run(()=>[...document.querySelectorAll('.compact-actions .copy')].filter(e=>e.getClientRects().length).length),0);
        const menuOpen=()=>!!document.querySelector('.message-menu:not([hidden])');
        await run(()=>document.querySelectorAll('.action-disclosure')[1].click());
        await wait(()=>!!document.querySelector('.message-menu:not([hidden]) .copy'));
        assert.equal(await run(()=>document.querySelectorAll('.message-menu:not([hidden])').length),1,'one menu card, not separate reaction and action bars');
        assert.equal(await run(()=>[...document.querySelectorAll('.compact-actions [aria-label="Read aloud"]')].filter(e=>e.getClientRects().length).length),1);
        assert.deepEqual(await run(()=>[...document.querySelectorAll('.message-menu:not([hidden]) .message-menu-actions button span')].map(e=>e.textContent)),['Reply','Copy','Read aloud','Pin','Retry']);
        await run(()=>{window.fixture.readButton=document.querySelector('.message-menu:not([hidden]) .read-aloud');document.querySelector('[aria-label="Hide message actions"]').click()});
        await wait(()=>!document.querySelector('.message-menu:not([hidden])'));
        assert.equal(await run(()=>window.fixture.readButton.isConnected),true,'closing the menu must not unmount active read-aloud playback');
        await run(()=>document.querySelectorAll('.action-disclosure')[1].click());
        await wait(menuOpen);
        assert.equal(await run(()=>window.fixture.readButton===document.querySelector('.message-menu:not([hidden]) .read-aloud')),true);
        await run(()=>document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true})));
        await wait(()=>!document.querySelector('.message-menu:not([hidden])'));

        await resize(320,640);
        await run(()=>document.querySelectorAll('.action-disclosure')[1].click());
        await wait(menuOpen);
        for(const r of await run(geometry))assert.ok(r.left>=-1&&r.right<=321,JSON.stringify(r));
        await run(()=>document.querySelector('.message-menu:not([hidden]) [aria-label="React 👍"]').click());
        await wait(()=>window.fixture.reactions.length===1);
        assert.equal(await run(menuOpen),false,'choosing a reaction closes the menu');
        await run(()=>document.querySelectorAll('.action-disclosure')[1].click());
        await wait(menuOpen);
        await run(()=>document.querySelector('.message-menu:not([hidden]) [aria-label="Reply to this message"], .message-menu:not([hidden]) .quote').click());
        await wait(()=>!!document.querySelector('.apex-agent-reply-quote'));
        await run(()=>{const a=window.fixture.personal.assistant;window.fixture.saved={messages:a.messages,receipts:a.adminReceipts};
          a.messages=a.messages.map(m=>({...m,eventId:'e1'}));
          a.adminReceipts=[{id:'r1',tool:'app.assistant.list',summary:'Listed assistants',ok:true,at:Date.now(),eventId:'e1'},{id:'r2',tool:'app.assistant.schedule_list',summary:'Listed schedules',ok:true,at:Date.now(),eventId:'e1'}];
          window.fixture.render();});
        await wait(()=>!!document.querySelector('.admin-notes'));
        assert.deepEqual(await run(()=>[...document.querySelectorAll('.admin-notes')].map(n=>[n.closest('article').classList.contains('assistant')?'reply':'yours',n.textContent])),[['reply','Listed assistants · Listed schedules']],'Alfred actions sit once under his reply, not in your message');
        await run(()=>{const a=window.fixture.personal.assistant;a.messages=a.messages.filter(m=>m.role==='human');window.fixture.render();});
        await wait(()=>!!document.querySelector('.admin-notes')?.closest('article.human'));
        assert.equal(await run(()=>!!document.querySelector('.admin-notes').closest('.assistant-chat-message')),false,'notes waiting under your message sit outside your bubble');
        await run(()=>{const a=window.fixture.personal.assistant;a.messages=window.fixture.saved.messages;a.adminReceipts=window.fixture.saved.receipts;window.fixture.render();});
        await wait(()=>!document.querySelector('.admin-notes'));
        await run(()=>document.querySelector('[aria-label="TL;DR mode"]').click());
        assert.equal(await run(()=>document.querySelector('[aria-label="TL;DR mode"]').getAttribute('aria-pressed')),'true');
        await run(()=>{const input=document.querySelector('textarea');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,Array(12).fill('A long message typed into the narrow phone composer.').join(String.fromCharCode(10)));input.dispatchEvent(new Event('input',{bubbles:true}));});
        await wait(()=>!!document.querySelector('.assistant-phone-send')&&!document.querySelector('.assistant-phone-send').disabled);
        for(const r of await run(geometry))assert.ok(r.left>=-1&&r.right<=321,JSON.stringify(r));
        assert.ok(await run(()=>{const r=document.querySelector('textarea').getBoundingClientRect();return r.height>44&&r.height<=144}),'long input grows and is capped');
        await run(()=>{const input=document.querySelector('textarea');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,'Please review this');input.dispatchEvent(new Event('input',{bubbles:true}));});
        await wait(()=>!!document.querySelector('.assistant-phone-send')&&!document.querySelector('.assistant-phone-send').disabled);
        await run(()=>document.querySelector('.assistant-phone-send').click());
        await wait(()=>window.fixture.sent.length===1);
        assert.match(await run(()=>window.fixture.sent[0]),/Please review this/);
        await run(()=>{const input=document.querySelector('input[type=file]');const files=new DataTransfer();files.items.add(new File(['example'],'long-attachment-name-for-small-phones.txt',{type:'text/plain'}));input.files=files.files;input.dispatchEvent(new Event('change',{bubbles:true}));});
        await wait(()=>!!document.querySelector('.attachment')&&!document.querySelector('.assistant-phone-send').disabled);
        for(const r of await run(geometry))assert.ok(r.left>=-1&&r.right<=321,JSON.stringify(r));
        await run(()=>document.querySelector('.attachment-remove').click());
        await run(()=>{window.fixture.taskContext={id:'t',project:'A very long project name for this compact screen',label:'Check the long destination and task reply layout',send:async text=>window.fixture.sent.push(text)};window.fixture.render();window.fixture.setPlan();});
        await wait(()=>!!document.querySelector('.plan-chip')&&!!document.querySelector('.assistant-composer-heading'));
        for(const r of await run(geometry))assert.ok(r.left>=-1&&r.right<=321,JSON.stringify(r));
        assert.ok(await run(()=>document.documentElement.scrollWidth<=innerWidth));
        await run(()=>{window.fixture.taskContext=null;window.fixture.render();document.querySelector('.plan-chip').click();document.querySelector('[aria-label=\"TL;DR mode\"]').click();});
        await run(()=>{window.fixture.personal.assistant.events=[{id:'queued',source:{kind:'human'},state:'received',receivedAt:Date.now()},{id:'active',source:{kind:'human'},state:'processing',receivedAt:Date.now()-12000}];window.fixture.render()});
        await wait(()=>!!document.querySelector('.ph-live'));
        assert.equal(await run(()=>document.querySelectorAll('.assistant-reply-progress').length),0);
        assert.ok(await run(()=>!!document.querySelector('.assistant-chat-transcript .ph-live')));
        assert.match(await run(()=>document.querySelector('.ph-live').textContent),/Alfred is working.*1 queued/);
        assert.ok(await run(()=>!!document.querySelector('.ph-live .thinking-glyph + .lc-phrase[aria-hidden=true]')));
        assert.equal(await run(()=>document.querySelector('.ph-live [role=status]').textContent),'Alfred is working…');
        assert.ok(await run(()=>!!document.querySelector('.ph-live .identicon.working')));
        for(const [width,height] of [[320,640],[393,852],[430,932],[393,430]]){
          await resize(width,height);
          assert.ok(await run(()=>document.querySelector('.ph-composer').getBoundingClientRect().height<=65));
          for(const r of await run(()=>[...document.querySelectorAll('.ph-working,.ph-working-toggle,.ph-stop')].map(e=>({left:e.getBoundingClientRect().left,right:e.getBoundingClientRect().right}))))assert.ok(r.left>=0&&r.right<=width,JSON.stringify(r));
        }
        await run(()=>document.querySelector('.ph-working-toggle').click());
        await wait(()=>document.querySelector('.ph-working-toggle').getAttribute('aria-expanded')==='true');
        assert.match(await run(()=>document.querySelector('.ph-progress').textContent),/preparing a reply/);
        const order=await run(()=>{const box=s=>document.querySelector('.ph-live '+s).getBoundingClientRect();return {name:box('.ph-by').bottom,top:box('.ph-progress').top,bottom:box('.ph-progress').bottom,line:box('.ph-working').top,lineEnd:box('.ph-working').bottom,queued:box('.ph-queued-count').top};});
        assert.ok(order.name<=order.top&&order.bottom<=order.line&&order.lineEnd<=order.queued,'the work opens above the working line and the queue stays below: '+JSON.stringify(order));
        await run(()=>document.querySelector('.ph-stop').click());
        await wait(()=>window.fixture.stopped.length===1);
        assert.deepEqual(await run(()=>window.fixture.stopped),['active']);
        await run(()=>{window.fixture.personal.offline=true;window.fixture.render()});
        await wait(()=>document.querySelector('.ph-stop').disabled);
        assert.equal(await run(()=>!!document.querySelector('.ph-live .identicon.working')),false);
        assert.match(await run(()=>document.querySelector('.ph-live').textContent),/Waiting for connection/);
        await run(()=>{window.fixture.personal.offline=false;window.fixture.personal.assistant.events[1].state='done';window.fixture.render()});
        await wait(()=>document.querySelector('.ph-live').textContent.includes('Alfred is waiting'));
        await run(()=>{window.fixture.personal.assistant.events[0].state='processing';window.fixture.render()});
        await wait(()=>document.querySelector('.ph-live').textContent.includes('Alfred is working'));
        assert.equal(await run(()=>document.querySelector('.ph-working-toggle').getAttribute('aria-expanded')),'false');
        await resize(393,852);
        fs.writeFileSync(${JSON.stringify(process.env.APEX_LAYOUT_SCREENSHOT ?? path.join(temp,'layout.png'))},(await win.webContents.capturePage()).toPNG());
        await run(()=>{window.fixture.cancelReply=window.fixture.personal.cancelReply;window.fixture.personal.cancelReply=undefined;window.fixture.render()});
        await wait(()=>!document.querySelector('.ph-stop'));
        assert.ok(await run(()=>!!document.querySelector('.ph-live')));
        await run(()=>{window.fixture.personal.cancelReply=window.fixture.cancelReply;window.fixture.render()});
        await run(()=>{window.fixture.personal.assistant.events=[];window.fixture.render()});
        await wait(()=>!document.querySelector('.ph-live'));
        await run(()=>window.fixture.type('/plan'));
        await wait(()=>!!document.querySelector('[role="option"]') && document.querySelector('textarea').value==='/plan');
        await run(()=>document.querySelector('textarea').dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,key:'Enter'})));
        await wait(()=>!!document.querySelector('.plan-chip') && document.querySelector('textarea').value==='');
        assert.equal(await run(()=>window.fixture.sent.length),1,'Plan command stays in the composer');
        await run(()=>window.fixture.type('Review the patch'));
        await wait(()=>!document.querySelector('.assistant-phone-send').disabled);
        await run(()=>document.querySelector('.assistant-phone-send').click());
        await wait(()=>window.fixture.sent.length===2);
        const planMessage = await run(()=>window.fixture.sent[1]);
        assert.ok(planMessage.startsWith('Plan only.'));
        assert.ok(planMessage.endsWith('Review the patch'));
        await wait(()=>!document.querySelector('.composer-plus').disabled);
        await run(()=>document.querySelector('.plan-chip').click());
        await wait(()=>!document.querySelector('.plan-chip'));
        await run(()=>window.fixture.type('/plan'));
        await wait(()=>!document.querySelector('.assistant-phone-send').disabled);
        await run(()=>document.querySelector('form.ph-composer').requestSubmit());
        await wait(()=>!!document.querySelector('.plan-chip') && document.querySelector('textarea').value==='');
        await run(()=>document.querySelector('.plan-chip').click());
        await wait(()=>!document.querySelector('.plan-chip'));
        await run(()=>document.querySelector('.composer-plus').click());
        await wait(()=>[...document.querySelectorAll('[role="option"]')].some(b=>b.querySelector('span')?.textContent==='Plan'&&!b.disabled));
        await run(()=>[...document.querySelectorAll('[role="option"]')].find(b=>b.querySelector('span')?.textContent==='Plan').click());
        await wait(()=>!!document.querySelector('.plan-chip'));
        await run(()=>document.querySelector('.plan-chip').click());
        await wait(()=>!document.querySelector('.plan-chip'));

        await run(()=>{window.fixture.phoneTab=true;window.fixture.render()});
        await wait(()=>!!document.querySelector('.alfred-dot-header'));
        assert.equal(await run(()=>document.querySelector('.alfred-dot-header h1').textContent),'Alfred');
        assert.equal(await run(()=>getComputedStyle(document.querySelector('.alfred-dot-header summary')).borderRadius),'50%');
        assert.equal(await run(()=>document.querySelectorAll('.alfred-dot-day').length),1);
        assert.ok(await run(()=>getComputedStyle(document.querySelector('.apex-agent-dot .human .ph-msg')).backgroundImage.includes('linear-gradient')));
        await run(()=>document.querySelector('.alfred-dot-header summary').click());
        await run(()=>[...document.querySelectorAll('.alfred-dot-header [role="menuitem"]')].find(b=>b.textContent==='Tasks').click());
        await wait(()=>!!document.querySelector('.alfred-dot-header [aria-label="Back to chat"]'));
        await run(()=>document.querySelector('.alfred-dot-header [aria-label="Back to chat"]').click());
        await wait(()=>!!document.querySelector('.alfred-dot-day'));
        assert.equal(await run(()=>document.querySelector('.alfred-dot-header details').open),false);
        await run(()=>{
          const f=window.fixture;
          f.oldMessage={id:'m1',eventId:'older',role:'human',kind:'chat',at:1,text:'First outgoing'};
          f.newMessage={id:'m2',eventId:'newer',role:'human',kind:'chat',at:2,text:'Latest outgoing'};
          f.unrelatedReply={id:'a1',eventId:'older',role:'assistant',kind:'chat',at:3,text:'Reply to first outgoing'};
          f.oldActive={id:'older',requestId:'o',source:{kind:'human'},state:'processing'};
          f.newQueued={id:'newer',requestId:'n',source:{kind:'human'},state:'received'};
          f.newActive={...f.newQueued,state:'processing'};
          f.setTranscript([f.oldMessage,f.newMessage,f.unrelatedReply],[f.oldActive,f.newQueued]);
        });
        await wait(()=>!!document.querySelector('[data-message-id="a1"]'));
        const seenBy=()=>[...document.querySelectorAll('.alfred-dot-seen')].map(e=>e.closest('[data-message-id]')?.dataset.messageId);
        assert.deepEqual(await run(seenBy),[],'an older reply does not mark a newer queued message Seen');
        const contrast=await run(()=>window.fixture.bubbleContrast());
        assert.ok(contrast.some(c=>c.look.startsWith('Clay Black dark own accent clear human P')),'your own message was measured');
        assert.deepEqual(contrast.filter(c=>!(c.ratio>=4.5)),[],'message text stays readable on its bubble in every look');
        await run(()=>{const f=window.fixture;f.setTranscript([f.oldMessage,f.newMessage,f.unrelatedReply],[f.newActive],true);});
        await wait(()=>document.querySelector('.ph-live')?.textContent.includes('Waiting for connection'));
        assert.deepEqual(await run(seenBy),[],'offline cached work does not mark a message Seen');
        await run(()=>{const f=window.fixture;f.setTranscript([f.oldMessage,f.newMessage,f.unrelatedReply],[f.newActive]);});
        await wait(()=>document.querySelector('.ph-live')?.textContent.includes('Alfred is working'));
        assert.deepEqual(await run(seenBy),['m2'],'Host processing marks only the matched newest outgoing message Seen');
        await run(()=>{const f=window.fixture;f.setTranscript([f.oldMessage,f.newMessage,f.unrelatedReply,{id:'a2',eventId:'newer',role:'assistant',kind:'chat',at:4,text:'Reply to latest outgoing'}],[]);});
        await wait(()=>!!document.querySelector('[data-message-id="a2"]') && !document.querySelector('.ph-live'));
        assert.deepEqual(await run(seenBy),['m2'],'a completed correlated reply keeps the receipt after the pending event leaves');
        await run(()=>{const f=window.fixture;f.setTranscript([f.oldMessage,f.newMessage,{id:'m3',role:'human',kind:'chat',at:5,text:'Unlinked outgoing'},{id:'a3',role:'assistant',kind:'chat',at:6,text:'Unlinked reply'},{id:'a2',eventId:'newer',role:'assistant',kind:'chat',at:4,text:'Reply to latest outgoing'}],[]);});
        await wait(()=>!!document.querySelector('[data-message-id="m3"]'));
        assert.deepEqual(await run(seenBy),[],'an unlinked newest outgoing message suppresses the receipt on older messages');

        await run(()=>{
          const f=window.fixture;
          f.longTranscript=Array.from({length:24},(_,i)=>({id:'history-'+i,role:'assistant',kind:'chat',at:i+1,text:'An earlier reply with enough text to make the transcript scroll.'}));
          f.setTranscript(f.longTranscript,[]);
        });
        await wait(()=>!!document.querySelector('[data-message-id="history-23"]'));
        await run(()=>{const f=window.fixture;f.setTranscript(f.longTranscript,[f.newActive]);});
        await wait(()=>!!document.querySelector('.ph-live'));
        const settled=()=>run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve([document.querySelector('.ph-working').getBoundingClientRect().bottom,document.querySelector('.ph-composer').getBoundingClientRect().top])))));
        const [folded]=await settled();
        for(const expanded of ['true','false']){
          await run(()=>document.querySelector('.ph-working-toggle').click());
          await wait(expanded==='true'?()=>!!document.querySelector('.ph-live .ph-progress'):()=>!document.querySelector('.ph-live .ph-progress'));
          const [line,composer]=await settled();
          assert.ok(Math.abs(line-folded)<=1&&line<=composer,'opening or folding the work leaves the working line under the thumb: '+JSON.stringify({expanded,folded,line,composer}));
        }
        await run(()=>{const f=window.fixture;f.setTranscript(f.longTranscript,[]);});
        await wait(()=>!document.querySelector('.ph-live'));
        await run(()=>{const list=document.querySelector('.apex-agent-tabpanel');list.dispatchEvent(new WheelEvent('wheel',{bubbles:true}));list.scrollTop=0;list.dispatchEvent(new Event('scroll'));window.fixture.type('Return to the newest message');});
        await wait(()=>!document.querySelector('.assistant-phone-send').disabled);
        await run(()=>document.querySelector('.assistant-phone-send').click());
        await wait(()=>window.fixture.sent.length===3);
        await run(()=>{
          const f=window.fixture;
          f.setTranscript([...f.longTranscript,{id:'newest-reply',role:'assistant',kind:'chat',at:50,text:'Newest reply'}],[]);
        });
        await wait(()=>!!document.querySelector('[data-message-id="newest-reply"]'));
        assert.ok(await run(()=>{const list=document.querySelector('.apex-agent-tabpanel');return list.scrollHeight-list.clientHeight-list.scrollTop<=2;}),'a new send returns to the newest reply');

        await resize(402,554);
        const reconnect=await run(async()=>{
          const f=window.fixture, panel=document.querySelector('.apex-agent-tabpanel');
          const input=document.querySelector('textarea'), form=input.form;
          const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          const states=[];
          const measure=stage=>{
            const last=document.querySelector('[data-message-id="newest-reply"] article');
            const box=document.querySelector('.apex-agent-all-composer').getBoundingClientRect();
            const active=document.querySelector('textarea');
            states.push({stage,stable:panel.isConnected&&active===input&&active.form===form,
              focused:document.activeElement===active,value:active.value,caret:active.selectionStart,
              gap:box.top-last.getBoundingClientRect().bottom,height:box.height,top:panel.scrollTop,
              field:active.offsetHeight,scrollHeight:panel.scrollHeight,
              status:form.querySelector('[role="status"].alfred-offline')?.innerText});
          };
          const route=async(online,home=true)=>{
            f.online=online;
            f.personal.offline=!online;
            f.personal.home=home?async()=>({}):undefined;
            f.flushSync(f.render);
            await frame();
          };
          document.documentElement.setAttribute('data-keyboard','');
          await route(false);
          input.focus();
          f.type('Short draft');
          await frame();
          measure('legacy');
          input.setSelectionRange(3,3);
          await route(true);
          measure('connected');
          f.type('Follow up on the previous reply. '.repeat(6));
          await frame();
          measure('expanded');
          f.type(input.value+'x');
          await frame();
          measure('continued');
          f.personal.queueMessage=f.personal.send;
          await route(false);
          measure('disconnected');
          delete f.personal.queueMessage;
          await route(true,false);
          measure('checking host');
          panel.dispatchEvent(new WheelEvent('wheel',{bubbles:true}));
          panel.scrollTop=360;
          panel.dispatchEvent(new Event('scroll'));
          await frame();
          measure('reading');
          await route(true);
          measure('resumed');
          await route(false,false);
          f.personal.offline=false;
          f.type('');
          f.render();
          document.documentElement.removeAttribute('data-keyboard');
          await frame();
          panel.scrollTop=panel.scrollHeight;
          await frame();
          return states;
        });
        for(const state of reconnect) {
          assert.ok(state.stable&&state.focused,'reconnect preserves focus and the chat nodes '+JSON.stringify(state));
          const long='Follow up on the previous reply. '.repeat(6);
          assert.equal(state.value,['legacy','connected'].includes(state.stage)?'Short draft':state.stage==='expanded'?long:long+'x');
          assert.equal(state.status,state.stage==='legacy'?'Offline':state.stage==='disconnected'?'Offline · Messages queue here':undefined,'show current delivery state in the open chat at '+state.stage);
          if(!['reading','resumed'].includes(state.stage)) assert.ok(state.gap>=-1&&state.gap<30,'latest reply above composer '+JSON.stringify(state));
        }
        const {connected,expanded,continued,reading,resumed}=Object.fromEntries(reconnect.map(row=>[row.stage,row]));
        assert.equal(connected.caret,3);
        assert.ok(expanded.height>connected.height+40,'typing expands the composer');
        assert.equal(expanded.field,140);
        assert.equal(continued.height,expanded.height,'continued typing stays at the height limit');
        assert.equal(continued.scrollHeight,expanded.scrollHeight);
        assert.ok(Math.abs(continued.top-expanded.top)<1,'another keystroke preserves the scroll offset');
        assert.ok([reading,resumed].every(state=>Math.abs(state.top-360)<2),'reading position survives a capability change');

        const saving=await run(async()=>{
          const f=window.fixture, saved=f.personal.assistant, writes=[];
          const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          let release;
          const gate=new Promise(resolve=>{release=resolve});
          f.personal.configureWorkspace=async ({profile})=>{
            writes.push(profile.access);
            await gate;
            f.personal.assistant={...saved,profile,revision:saved.revision+1};
            return f.personal.assistant;
          };
          f.personal.assistant={...saved,profile:{access:'ask',backend:{kind:'agent',tool:'codex',model:'fixture'}}};
          f.personal.home=async()=>({});
          f.online=true;
          f.flushSync(f.render);
          document.querySelector('.al-pill').click();
          await frame();
          const pick=label=>Array.from(document.querySelectorAll('.al-access [role=radio]')).find(e=>e.textContent===label).click();
          pick('Read only');
          await frame();
          pick('Ask first');
          await frame();
          f.online=false;
          f.flushSync(f.render);
          release();
          await frame();
          f.online=true;
          f.flushSync(f.render);
          await frame();
          const notice=document.querySelector('.al-home-toast .al-toast-box[data-problem]');
          const status={writes,notice:!!notice,undo:!!notice?.querySelector('.al-toast-undo'),
            saved:f.personal.assistant.profile.access,shown:document.querySelector('.al-pill span:last-of-type').textContent};
          Object.assign(f.personal,{assistant:saved,home:undefined,configureWorkspace:undefined});
          f.online=false;
          f.flushSync(f.render);
          await frame();
          return status;
        });
        assert.deepEqual(saving,{writes:['read'],notice:true,undo:false,saved:'read',shown:'Read only'},'an interrupted setting prompts a check and never replays the queued change');

        // Landscape Alfred + menu stays inside the viewport, clear of the header, and does not raise the keyboard on tap.
        await resize(874,402);
        await run(()=>{document.querySelector('textarea').focus();document.querySelector('.composer-plus').click();});
        await wait(()=>!!document.querySelector('.composer-menu [role="option"]'));
        const landscapeMenu = await run(()=>{
          const menu=document.querySelector('.composer-menu');
          const header=document.querySelector('.alfred-dot-header');
          const composer=document.querySelector('.apex-agent-all-composer');
          const input=menu.querySelector('input');
          const first=menu.querySelector('[role="option"]');
          const mr=menu.getBoundingClientRect(), hr=header.getBoundingClientRect(), cr=composer.getBoundingClientRect(), fr=first.getBoundingClientRect();
          const hit=document.elementFromPoint(fr.left+fr.width/2, fr.top+fr.height/2);
          return {
            activeTag: document.activeElement?.tagName ?? '',
            menuTop: mr.top, menuBottom: mr.bottom, menuLeft: mr.left, menuRight: mr.right,
            headerBottom: hr.bottom, composerTop: cr.top,
            inputTop: input.getBoundingClientRect().top,
            hitInMenu: !!hit && menu.contains(hit),
          };
        });
        assert.notEqual(landscapeMenu.activeTag,'INPUT','tapping + on phone does not auto-focus the filter input');
        assert.notEqual(landscapeMenu.activeTag,'TEXTAREA','tapping + on phone blurs the message box so the keyboard steps aside');
        assert.ok(landscapeMenu.menuTop>=landscapeMenu.headerBottom-1,JSON.stringify(landscapeMenu));
        assert.ok(landscapeMenu.menuBottom<=landscapeMenu.composerTop+1,JSON.stringify(landscapeMenu));
        assert.ok(landscapeMenu.inputTop>=landscapeMenu.menuTop&&landscapeMenu.hitInMenu,JSON.stringify(landscapeMenu));

        // When the keyboard IS up in landscape (e.g. tapping the filter input), the menu fits cleanly inside the 185px viewport with both filter and full first option reachable.
        await run(()=>{document.documentElement.style.setProperty('--ph-height','185px');document.documentElement.setAttribute('data-keyboard','');});
        await wait(()=>{
          const m=document.querySelector('.composer-menu');
          return !!m && m.getBoundingClientRect().top>=0 && m.getBoundingClientRect().bottom<=185;
        });
        const kbMenu = await run(()=>{
          const menu=document.querySelector('.composer-menu');
          const input=menu.querySelector('input');
          const list=menu.querySelector('[role="listbox"]');
          const first=menu.querySelector('[role="option"]');
          const mr=menu.getBoundingClientRect(), ir=input.getBoundingClientRect(), lr=list.getBoundingClientRect(), fr=first.getBoundingClientRect();
          const inputHit=document.elementFromPoint(ir.left+ir.width/2, ir.top+ir.height/2);
          const firstHit=document.elementFromPoint(fr.left+fr.width/2, fr.top+fr.height/2);
          return {
            menuTop: mr.top, menuBottom: mr.bottom,
            listHeight: lr.height,
            firstVisibleHeight: Math.min(fr.bottom, lr.bottom) - Math.max(fr.top, lr.top),
            inputHitInMenu: !!inputHit && menu.contains(inputHit),
            firstHitInMenu: !!firstHit && menu.contains(firstHit),
          };
        });
        assert.ok(kbMenu.menuTop>=0&&kbMenu.menuBottom<=185,JSON.stringify(kbMenu));
        assert.ok(kbMenu.listHeight>=44&&kbMenu.firstVisibleHeight>=40,JSON.stringify(kbMenu));
        assert.ok(kbMenu.inputHitInMenu&&kbMenu.firstHitInMenu,JSON.stringify(kbMenu));

        // Multiline draft (6 lines) + simulated 185px keyboard viewport: filter and results must remain visible, non-collapsed, and hit-testable.
        await run(()=>{
          document.documentElement.style.removeProperty('--ph-height');
          document.documentElement.removeAttribute('data-keyboard');
          document.querySelector('.composer-plus').click();
        });
        await wait(()=>!document.querySelector('.composer-menu'));
        await run(()=>{window.fixture.type('Line 1\\nLine 2\\nLine 3\\nLine 4\\nLine 5\\nLine 6');});
        await wait(()=>document.querySelector('textarea').getBoundingClientRect().height>=120);
        await run(()=>{document.querySelector('.composer-plus').click();});
        await wait(()=>!!document.querySelector('.composer-menu [role="option"]'));
        // Without keyboard, the 6-line draft menu still fits cleanly above the composer.
        const multilineNoKb = await run(()=>{
          const m=document.querySelector('.composer-menu').getBoundingClientRect();
          const c=document.querySelector('.apex-agent-all-composer').getBoundingClientRect();
          return {menuTop: m.top, menuBottom: m.bottom, composerTop: c.top};
        });
        assert.ok(multilineNoKb.menuTop>=0&&multilineNoKb.menuBottom<=multilineNoKb.composerTop+1,JSON.stringify(multilineNoKb));
        await run(()=>{
          document.querySelector('.composer-menu input').focus();
          document.documentElement.style.setProperty('--ph-height','185px');
          document.documentElement.setAttribute('data-keyboard','');
        });
        await wait(()=>{
          const m=document.querySelector('.composer-menu');
          return !!m && m.getBoundingClientRect().bottom<=185 && m.getBoundingClientRect().top>=0;
        });
        const multilineKbMenu = await run(()=>{
          const menu=document.querySelector('.composer-menu');
          const input=menu.querySelector('input');
          const list=menu.querySelector('[role="listbox"]');
          const first=menu.querySelector('[role="option"]');
          const mr=menu.getBoundingClientRect(), ir=input.getBoundingClientRect(), lr=list.getBoundingClientRect(), fr=first.getBoundingClientRect();
          const inputHit=document.elementFromPoint(ir.left+ir.width/2, ir.top+ir.height/2);
          const firstHit=document.elementFromPoint(fr.left+fr.width/2, fr.top+fr.height/2);
          return {
            menuTop: mr.top, menuBottom: mr.bottom,
            listHeight: lr.height,
            firstVisibleHeight: Math.min(fr.bottom, lr.bottom) - Math.max(fr.top, lr.top),
            inputHitInMenu: !!inputHit && menu.contains(inputHit),
            firstHitInMenu: !!firstHit && menu.contains(firstHit),
          };
        });
        assert.ok(multilineKbMenu.menuTop>=0&&multilineKbMenu.menuBottom<=185,JSON.stringify(multilineKbMenu));
        assert.ok(multilineKbMenu.listHeight>=44&&multilineKbMenu.firstVisibleHeight>=40,JSON.stringify(multilineKbMenu));
        assert.ok(multilineKbMenu.inputHitInMenu&&multilineKbMenu.firstHitInMenu,JSON.stringify(multilineKbMenu));

        // Typing a filter query keeps the matched option visible and hit-testable.
        await run(()=>{
          const input=document.querySelector('.composer-menu input');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'photo');
          input.dispatchEvent(new Event('input',{bubbles:true}));
        });
        await wait(()=>document.querySelectorAll('.composer-menu [role="option"]').length===1);
        const filteredKbMenu = await run(()=>{
          const menu=document.querySelector('.composer-menu');
          const first=menu.querySelector('[role="option"]');
          const mr=menu.getBoundingClientRect(), fr=first.getBoundingClientRect();
          const hit=document.elementFromPoint(fr.left+fr.width/2, fr.top+fr.height/2);
          return {menuTop: mr.top, menuBottom: mr.bottom, label: first.querySelector('span')?.textContent ?? '', hitInMenu: !!hit && menu.contains(hit)};
        });
        assert.ok(filteredKbMenu.menuTop>=0&&filteredKbMenu.menuBottom<=185&&filteredKbMenu.hitInMenu,JSON.stringify(filteredKbMenu));

        // Even tighter keyboard viewport (140px) keeps filter + first option reachable inside the visible surface.
        await run(()=>{
          const input=document.querySelector('.composer-menu input');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'');
          input.dispatchEvent(new Event('input',{bubbles:true}));
          document.documentElement.style.setProperty('--ph-height','140px');
        });
        await wait(()=>{
          const m=document.querySelector('.composer-menu');
          return !!m && m.getBoundingClientRect().bottom<=140 && m.getBoundingClientRect().top>=0;
        });
        const tightKbMenu = await run(()=>{
          const menu=document.querySelector('.composer-menu');
          const input=menu.querySelector('input');
          const list=menu.querySelector('[role="listbox"]');
          const first=menu.querySelector('[role="option"]');
          const mr=menu.getBoundingClientRect(), ir=input.getBoundingClientRect(), lr=list.getBoundingClientRect(), fr=first.getBoundingClientRect();
          const inputHit=document.elementFromPoint(ir.left+ir.width/2, ir.top+ir.height/2);
          const firstHit=document.elementFromPoint(fr.left+fr.width/2, fr.top+Math.min(fr.height/2, Math.max(2, lr.bottom-fr.top-2)));
          return {
            menuTop: mr.top, menuBottom: mr.bottom,
            listHeight: lr.height,
            inputHitInMenu: !!inputHit && menu.contains(inputHit),
            firstHitInMenu: !!firstHit && menu.contains(firstHit),
          };
        });
        assert.ok(tightKbMenu.menuTop>=0&&tightKbMenu.menuBottom<=140,JSON.stringify(tightKbMenu));
        assert.ok(tightKbMenu.listHeight>=44&&tightKbMenu.inputHitInMenu&&tightKbMenu.firstHitInMenu,JSON.stringify(tightKbMenu));

        // Clearing the keyboard and draft returns the menu cleanly above the composer.
        await run(()=>{
          document.documentElement.style.removeProperty('--ph-height');
          document.documentElement.removeAttribute('data-keyboard');
          window.fixture.type('');
        });
        await wait(()=>{
          const m=document.querySelector('.composer-menu');
          const c=document.querySelector('.apex-agent-all-composer');
          return !!m && m.getBoundingClientRect().bottom<=c.getBoundingClientRect().top+1;
        });
        await run(()=>{document.querySelector('.composer-plus').click();});
        await wait(()=>!document.querySelector('.composer-menu'));

        await run(()=>{window.fixture.phone=false;window.fixture.phoneTab=false;window.fixture.render()});
        await resize(1100,850);
        await wait(()=>!!document.querySelector('.apex-agent-all-send'));
        await run(()=>document.querySelector('.composer-plus').click());
        await wait(()=>!!document.querySelector('.composer-menu input'));
        assert.equal(await run(()=>document.activeElement===document.querySelector('.composer-menu input')),true,'desktop + still auto-focuses the filter input');
        await run(()=>document.querySelector('.composer-plus').click());
        await wait(()=>!document.querySelector('.composer-menu'));
        assert.equal(await run(()=>document.querySelectorAll('.assistant-phone-send').length),0);
        assert.equal(await run(()=>document.querySelectorAll('.compact-actions').length),0);
        assert.ok(await run(()=>document.querySelectorAll('.message-primary-actions .copy').length)>0);
        await run(()=>{window.fixture.personal.assistant.look={color:'#12835c'};window.fixture.personal.assistant.events=[
          {id:'desktop-active',source:{kind:'human'},state:'processing',receivedAt:Date.now()-12000},
          {id:'desktop-next',source:{kind:'human'},state:'received'}];window.fixture.render()});
        await wait(()=>!!document.querySelector('.working-line .bubble-stop'));
        assert.equal(await run(()=>document.querySelectorAll('.ph-live').length),0);
        await run(()=>{window.fixture.embedded=true;window.fixture.personal.home={};window.fixture.render()});
        await wait(()=>!!document.querySelector('.bubble.writing .thinking-glyph + .lc-phrase[aria-hidden=true]'));
        assert.equal(await run(()=>document.querySelectorAll('form .bubble-stop, .assistant-reply-progress').length),0);
        assert.equal(await run(()=>document.querySelector('.bot-row > .identicon-md.working').getBoundingClientRect().width),36);
        await run(()=>{document.documentElement.dataset.deckTheme='clay'});
        assert.equal(await run(()=>Math.round(document.querySelector('.bot-row > .identicon-md.working').getBoundingClientRect().width)),21);
        assert.equal(await run(()=>getComputedStyle(document.querySelector('.bubble.writing')).getPropertyValue('--agent-color').trim()),'#12835c');
        assert.match(await run(()=>document.querySelector('.working-right .working-time').textContent),/^1 queued · [0-9]+s$/);

        await run(()=>{window.fixture.stopButton=document.querySelector('.working-right .bubble-stop');window.fixture.stream('Partial reply')});
        await wait(()=>document.querySelector('.bubble.writing .draft-text')?.textContent==='Partial reply');
        assert.equal(await run(()=>document.querySelector('.working-right .bubble-stop')===window.fixture.stopButton),true);
        assert.equal(await run(()=>getComputedStyle(window.fixture.stopButton).fontSize),'11px');
        await run(()=>{window.fixture.type('Keep this draft');document.querySelector('.working-right .bubble-stop').click()});
        await wait(()=>window.fixture.stopped.at(-1)==='desktop-active');
        await run(()=>document.querySelector('textarea').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})));
        assert.deepEqual(await run(()=>window.fixture.stopped.slice(-2)),['desktop-active','desktop-active']);
        assert.equal(await run(()=>document.querySelector('textarea').value),'Keep this draft');
        await run(()=>{window.fixture.personal.assistant.events[0].state='received';window.fixture.render()});
        await wait(()=>document.querySelector('.working-line.quiet .working-status')?.textContent==='Queued');
        await run(()=>{window.fixture.personal.queueMessage=async()=>{};window.fixture.render()});
        await wait(()=>document.querySelector('.working-line.quiet .working-status')?.textContent==='Accepted · Queued');
        await run(()=>{
          const f=window.fixture;
          f.deliveryActions=[];
          f.originalShell=window.apexDeck;
          window.apexDeck={...f.originalShell,clipboard:{writeText:async text=>{f.copied=text}}};
          f.personal.delivery={
            pending:[{id:'old',text:'An earlier message',state:'review',problem:'Check this message.',shareOnRemove:'discarded'}],
            retry:id=>f.deliveryActions.push(['retry',id]),
            discard:id=>{if (!f.canDiscard) throw Error('storage'); f.deliveryActions.push(['discard',id]);},
          };
          f.deliveryClick=label=>[...document.querySelectorAll('.al-delivery button')].find(b=>b.textContent===label).click();
          f.render();
        });
        await wait(()=>document.querySelector('.al-delivery [role=status]')?.textContent==='Needs review');
        await run(()=>window.fixture.deliveryClick('Copy text'));
        await wait(()=>document.querySelector('.al-delivery')?.textContent.includes('Copied'));
        assert.equal(await run(()=>window.fixture.copied),'An earlier message');
        await run(()=>window.fixture.deliveryClick('Retry same request'));
        await run(()=>window.fixture.deliveryClick('Remove…'));
        await wait(()=>document.querySelector('.al-delivery')?.textContent.includes('Keep'));
        assert.match(await run(()=>document.querySelector('.al-delivery').textContent), /This also removes the shared items from Deck’s inbox/);
        await run(()=>{window.fixture.personal.delivery.pending[0].shareOnRemove='return';window.fixture.render()});
        await wait(()=>document.querySelector('.al-delivery').textContent.includes('The shared items will return to Deck’s inbox.'));
        await run(()=>{
          const f=window.fixture;
          Object.assign(f.personal.delivery.pending[0],{shareOnRemove:'accepted',problem:'Accepted. Check device storage and remove the local copy.'});
          f.render();
        });
        await wait(()=>document.querySelector('.al-delivery').textContent.includes('The machine already accepted this message.'));
        assert.match(await run(()=>document.querySelector('.al-delivery').textContent), /clears the shared items from Deck’s inbox without sending them again/);
        await run(()=>window.fixture.deliveryClick('Keep'));
        assert.deepEqual(await run(()=>window.fixture.deliveryActions),[['retry','old']]);
        await run(()=>window.fixture.deliveryClick('Remove…'));
        await wait(()=>document.querySelector('.al-delivery')?.textContent.includes('Remove from queue'));
        await run(()=>window.fixture.deliveryClick('Remove from queue'));
        await wait(()=>!!document.querySelector('.al-delivery [role=alert]'));
        await run(()=>{window.fixture.canDiscard=true;window.fixture.deliveryClick('Remove from queue')});
        assert.deepEqual(await run(()=>window.fixture.deliveryActions),[['retry','old'],['discard','old']]);
        assert.equal(await run(()=>document.querySelector('textarea').value),'Keep this draft');
        await run(()=>{window.apexDeck=window.fixture.originalShell;delete window.fixture.personal.delivery;window.fixture.render()});
        assert.equal(await run(()=>document.querySelectorAll('.working-line-companion, .bot-row > .identicon.working').length),0);
        assert.equal(await run(()=>document.querySelectorAll('.working-line.quiet .working-dots i').length),3);
        assert.equal(await run(()=>document.querySelector('.working-right .bubble-stop').disabled),false);
        await run(()=>{window.fixture.personal.assistant.events[0].state='processing';window.fixture.personal.offline=true;window.fixture.render()});
        await wait(()=>document.querySelector('.working-line.quiet .working-status')?.textContent==='Waiting for connection');
        assert.equal(await run(()=>document.querySelectorAll('.working-line-companion, .bot-row > .identicon.working').length),0);
        assert.equal(await run(()=>document.querySelector('.working-right .working-time').textContent),'1 queued');
        assert.equal(await run(()=>document.querySelector('.working-right .bubble-stop').disabled),true);
        await run(()=>{window.fixture.personal.assistant.events=[];window.fixture.render()});
        await wait(()=>!document.querySelector('.working-line .bubble-stop'));

        await resize(393,852);
        await run(()=>{
          const f=window.fixture;
          f.phone=f.phoneTab=true;f.embedded=false;
          f.history=Array.from({length:501},(_,i)=>({id:'page-'+i,role:'assistant',kind:'chat',at:i+1,text:'Saved reply '+i}));
          f.personal.assistant={...f.personal.assistant,hostId:'paged-1'};
          f.setTranscript(f.history.slice(0,50),[]);
          f.topOf=id=>document.querySelector('[data-message-id="page-'+id+'"] > article').getBoundingClientRect().top;
          f.readEarlier=()=>{
            const list=document.querySelector('.apex-agent-tabpanel');
            list.dispatchEvent(new WheelEvent('wheel',{bubbles:true}));list.scrollTop=0;list.dispatchEvent(new Event('scroll'));
          };
          f.more=()=>document.querySelector('.al-retained-history button').click();
          f.pageAndReopen=()=>{
            f.flushSync(f.more);
            const afterPaging=f.topOf(416);
            f.focusTask=null;f.instance='reopen';
            f.flushSync(f.render);
            return {afterPaging,afterReopen:f.topOf(416)};
          };
        });
        await wait(()=>!!document.querySelector('[data-message-id="page-49"]'));
        const countRows=()=>document.querySelectorAll('.assistant-entry-group').length;
        const earlierLabel=()=>document.querySelector('.al-retained-history button')?.textContent.trim();
        assert.equal(await run(countRows),50);
        assert.equal(await run(earlierLabel),undefined);
        await run(()=>window.fixture.setTranscript(window.fixture.history.slice(0,51),[]));
        await wait(()=>!!document.querySelector('[data-message-id="page-50"]'));
        assert.equal(await run(earlierLabel),'Show 1 earlier message');
        assert.equal(await run(countRows),50);
        await run(()=>window.fixture.setTranscript(window.fixture.history.slice(0,500),[]));
        await wait(()=>!!document.querySelector('[data-message-id="page-499"]'));
        assert.equal(await run(countRows),50);
        assert.equal(await run(earlierLabel),'Show 50 earlier messages');
        assert.match(await run(()=>document.querySelector('.al-retained-history').textContent),/up to 500 recent messages/);
        const previousTop=await run(()=>{const f=window.fixture;f.readEarlier();return f.topOf(450)});
        await run(()=>window.fixture.more());
        await wait(()=>!!document.querySelector('[data-message-id="page-400"]'));
        assert.equal(await run(countRows),100);
        const nextTop=await run(()=>window.fixture.topOf(450));
        assert.ok(Math.abs(nextTop-previousTop)<2,'prepending preserves the reading position '+JSON.stringify({previousTop,nextTop}));
        await run(()=>{
          const f=window.fixture;
          f.personal.ref={hostId:'paged-1',assistantId:'a'};
          f.cached=f.personal.assistant;
          f.personal.assistant=null;f.personal.offline=true;f.personal.problem='Connecting';
          f.instance='phone-reopen';f.render();
        });
        await wait(()=>!document.querySelector('[data-message-id="page-450"]'));
        await run(()=>{
          const f=window.fixture;
          const list=document.querySelector('.apex-agent-tabpanel');
          list.dispatchEvent(new Event('scroll'));
          f.personal.assistant=f.cached;f.personal.offline=false;f.personal.problem=undefined;f.render();
        });
        await wait(()=>!!document.querySelector('[data-message-id="page-499"]'));
        assert.equal(await run(countRows),100,'reconnecting the phone keeps its page');
        assert.ok(Math.abs(await run(()=>window.fixture.topOf(450))-previousTop)<2,'the phone restores the saved position after loading its assistant');
        await run(()=>window.fixture.setTranscript(window.fixture.history.slice(1),[]));
        await wait(()=>!!document.querySelector('[data-message-id="page-500"]'));
        assert.equal(await run(countRows),101);
        assert.ok(Math.abs(await run(()=>window.fixture.topOf(450))-previousTop)<2,'live replies keep the same first row');
        await run(()=>{
          const f=window.fixture;
          f.history[420].taskId='removed';
          f.history[370].taskId='purged';
          f.personal.assistant={...f.personal.assistant,tasks:[{id:'removed',deletedAt:1,status:'done',receipts:[]}],purgedDelegatedTaskIds:['purged']};
          f.setTranscript(f.history.slice(1),[]);
        });
        await wait(()=>!document.querySelector('[data-message-id="page-420"]'));
        await run(()=>{window.fixture.readEarlier();window.fixture.more()});
        await wait(()=>!!document.querySelector('[data-message-id="page-360"]'));
        assert.equal(await run(()=>document.querySelectorAll('[data-message-id="page-370"],[data-message-id="page-420"]').length),0);
        const readingTop=await run(()=>window.fixture.topOf(401));
        await run(()=>{
          const f=window.fixture;
          const ids=[...document.querySelectorAll('.assistant-entry-group')].map(el=>el.dataset.messageId);
          f.setTranscript(f.history.filter(m=>m.id!==ids[0]&&m.id!==ids[5]).slice(1),[]);
        });
        await wait(()=>document.querySelectorAll('.assistant-entry-group').length===148);
        assert.ok(Math.abs(await run(()=>window.fixture.topOf(401))-readingTop)<2,'discarding a page cursor keeps the visible article in place');
        await run(()=>{
          const f=window.fixture;
          const list=document.querySelector('.apex-agent-tabpanel');
          list.scrollTop=list.scrollHeight;list.dispatchEvent(new Event('scroll'));
        });
        await wait(()=>document.querySelectorAll('.assistant-entry-group').length===50);
        const bottomGap=await run(()=>{
          const f=window.fixture;
          f.instance='at-bottom';f.flushSync(f.render);
          const list=document.querySelector('.apex-agent-tabpanel');
          return list.scrollHeight-list.clientHeight-list.scrollTop;
        });
        assert.ok(Math.abs(bottomGap)<2,'returning at the latest reply stays pinned');
        await run(()=>{
          const f=window.fixture;
          f.history[410]={...f.history[410],kind:'approval',role:'system',taskId:'closed'};
          f.setTranscript(f.history.slice(1),[]);
        });
        await wait(()=>!!document.querySelector('[data-message-id="page-500"]'));
        assert.equal(await run(countRows),50,'a historical approval with no live decision does not pin the page open');
        await run(()=>{
          const f=window.fixture;
          f.personal.assistant={...f.personal.assistant,conversationFrom:425};f.render();
        });
        await wait(()=>!document.querySelector('[data-message-id="page-360"]'));
        assert.equal(await run(countRows),50);
        assert.equal(await run(earlierLabel),'Show 26 earlier messages');
        await run(()=>{window.fixture.readEarlier();window.fixture.more()});
        await wait(()=>!!document.querySelector('[data-message-id="page-425"]'));
        assert.equal(await run(countRows),76);
        assert.equal(await run(earlierLabel),undefined);
        await run(()=>{
          const f=window.fixture;
          f.phone=f.phoneTab=false;f.embedded=true;
          f.personal.assistant={...f.personal.assistant,hostId:'paged-2',tasks:[],purgedDelegatedTaskIds:[]};
          f.render();
        });
        await wait(()=>document.querySelectorAll('.assistant-workspace .assistant-entry-group').length===50);
        assert.equal(await run(earlierLabel),'Show 26 earlier messages');
        await run(()=>{const f=window.fixture;f.focusTask={key:'page-427',nonce:27};f.render()});
        await wait(()=>!!document.querySelector('[data-message-id="page-427"] > article.is-highlighted'));
        assert.equal(await run(()=>getComputedStyle(document.querySelector('[data-message-id="page-427"] > article')).animationName),'msg-highlight');
        await run(()=>{window.fixture.focusTask=null;window.fixture.render()});
        await run(()=>{
          const f=window.fixture;
          const messages=f.personal.assistant.messages.map(m=>m.id==='page-500'?{...m,text:'Expanded last reply. '.repeat(24)}:m);
          f.setTranscript(messages,[]);
        });
        await wait(()=>document.querySelector('[data-message-id="page-500"]')?.textContent.includes('Expanded last reply.'));
        await run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        assert.equal(await run(countRows),74);
        assert.ok(await run(()=>{
          const row=document.querySelector('[data-message-id="page-427"] > article').getBoundingClientRect();
          const panel=document.querySelector('.apex-agent-tabpanel').getBoundingClientRect();
          return row.bottom>panel.top && row.top<panel.bottom;
        }),'the older reply is visible after opening it from Work');
        await run(()=>{
          const f=window.fixture;
          f.personal.ref={hostId:'paged-2',assistantId:'b'};
          f.personal.assistant={...f.personal.assistant,id:'b',tasks:[{id:'approve',goal:'Review',updatedAt:427,receipts:[],status:'needsYou',decision:{id:'d',status:'open',kind:'command',prompt:'Earlier decision'}}]};
          f.history[426]={...f.history[426],taskId:'approve',kind:'approval',role:'system'};
          f.setTranscript(f.history.slice(1),[]);
        });
        await wait(()=>!!document.querySelector('[data-task-id="approve"]'));
        assert.equal(await run(earlierLabel),'Show 1 earlier message');
        await run(()=>{const f=window.fixture;f.focusTask={key:JSON.stringify(['personal','paged-2','b','approve']),nonce:28};f.render()});
        await wait(()=>!!document.querySelector('[data-task-id="approve"] > article.is-highlighted'));
        await run(()=>{
          const f=window.fixture;
          f.personal.assistant={...f.personal.assistant,id:'c',tasks:[],conversationFrom:0};
          f.personal.ref={hostId:'paged-2',assistantId:'c'};
          f.focusTask={key:'page-416',nonce:29};f.render();
        });
        await wait(()=>!!document.querySelector('[data-message-id="page-416"] > article.is-highlighted'));
        const focusedTop=await run(()=>{const f=window.fixture;f.readEarlier();return f.topOf(416)});
        const restored=await run(()=>window.fixture.pageAndReopen());
        const positions=JSON.stringify({focusedTop,...restored});
        assert.ok(Math.abs(restored.afterPaging-focusedTop)<2,'a handled focus does not block paging '+positions);
        assert.ok(Math.abs(restored.afterReopen-focusedTop)<2,'the saved page and reading position restore together '+positions);
        assert.ok(await run(()=>!!document.querySelector('[data-message-id="page-366"]')&&!document.querySelector('article.is-highlighted')));
        await run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        assert.ok(Math.abs(await run(()=>window.fixture.topOf(416))-focusedTop)<2,'the saved position remains stable after layout');
        await run(()=>{const f=window.fixture;f.clearedAt=480;f.render()});
        await wait(()=>document.querySelectorAll('.assistant-entry-group').length===21);
        assert.equal(await run(earlierLabel),undefined);
        assert.equal(await run(()=>document.querySelector('textarea').value),'Keep this draft');
        win.destroy();app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result=await runElectronScenario(electron,main,temp,{attempts:1, timeoutMs:process.platform==='win32'?150000:60000});
    assert.equal(result.code,0,result.output || (result.code === null ? 'Electron did not finish before the scenario timeout' : 'Electron exited without a result'));
  }finally{await server.close();fs.rmSync(temp,{recursive:true,force:true});}
});
