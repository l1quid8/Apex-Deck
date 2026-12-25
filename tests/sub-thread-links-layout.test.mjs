import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { transform } from 'sucrase';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The real ChatPane with the real stylesheets: a parent whose reply has a sub-thread, then that sub-thread.
// Presses go through the pane's own handlers. The phone's rows are measured with its own stylesheet.
test('sub-thread links: ↳ under the reply, ↰ at the top, and the way back lands on the reply', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'sub-thread-links-'));
  const page = (body) => `<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="test-root"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client'; import '/src/styles.css';
    const root=createRoot(document.getElementById('test-root'));
    const long='A sub-thread whose title is far too long to fit on one line of any phone or any narrow pane, '.repeat(3);
    const said=(human,text)=>({human,text,originSeq:human?10:11,speakerLabel:human?'You':'Opussy'});
    const seed={parentId:'p1',parentTitle:'Auth refactor',branchOriginSeq:11,createdAt:1000,prompt:said(true,'Key replay checks on seq?'),reply:said(false,('Use origin_seq. '+'It stays put on revert. ').repeat(400))};
    ${body}
  </script></body></html>`;
  const phoneSource = fs.readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  const from = phoneSource.indexOf('  const landOn = ('), to = phoneSource.indexOf('  useEffect(() => {\n    const jump = searchJump.current;', from);
  assert.ok(from >= 0 && to > from, "the phone's landing is where this test cuts it");
  const landing = transform(phoneSource.slice(from, to), { transforms: ['typescript'] }).code;
  const pages = {
    '/links-desktop': page(`
      import {ChatPane} from '/src/ChatPane.tsx'; import {getBackend} from '/src/backend.ts';
      const bot={id:'bot',display_name:'Opussy',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
      // The parent was cut back once, so each message's place (seq) differs from its stable one (originSeq).
      const parent=[0,1,2,3].map(seq=>({seq,originSeq:seq+10,at:1000+seq*1000,speaker:seq%2?{kind:'bot',id:'bot'}:{kind:'human'},text:(seq%2?'Answer ':'Question ')+seq}));
      const runNote={seq:0,originSeq:20,at:1000,speaker:{kind:'bot',id:'apex-agent'},text:'Goal started: Review the change'};
      const rooms={run:{transcript:[runNote]},p1:{transcript:parent},c1:{transcript:[],subThreadSeed:seed}};
      const backend={...await getBackend(),
        roomCreate:async()=>{throw Error('no room is made here');},
        roomState:async id=>({recovery_seq:1,snapshot:{participants:[bot],options:{policy:'mention',max_bot_hops:3},...rooms[id]},active:[],approvals:[]}),
        roomClose:async()=>{},roomSteps:async()=>null,onRoomEvent:async()=>()=>{},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{}};
      const targets=[{id:'c1',title:'Token reuse test',branchOriginSeq:11,startedAt:9000},{id:'c2',title:long,startedAt:3500},{id:'c3',title:'Older one'}];
      window.fixture={asked:[],revealed:[],show(id,props={}){root.render(React.createElement('div',{className:'pane-body',style:{height:'100vh'}},React.createElement(ChatPane,{key:id,pane:{id,workspaceId:'w1',kind:'chat',title:id},cwd:'/tmp/project',agents:[],backend,focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[],
        subThreads:id==='p1'?targets:[],parentThread:id==='c1'?{id:'p1',title:'Auth refactor, renamed',open:true}:undefined,
        onOpenThreadCitation:target=>window.fixture.asked.push(target),onCitationRevealed:(...args)=>window.fixture.revealed.push(args),...props})));}};
      window.ready=true;`),
    '/links-phone': page(`
      import '/src/phone/phone.css'; import {ParentThreadLink,SubThreadLinks} from '/src/SubThreadLinks.tsx';
      const h=React.createElement;
      // The phone's own landing, cut from its source, on a goal reply followed by its sub-thread links.
      const searchHighlightTimer={current:null},searchHighlightNode={current:null},stick=()=>{};
      ${landing}
      window.land=()=>landOn(document.querySelector('.ph-said[data-seq="3"]'));
      root.render(h('div',{className:'ph-app'},h('div',{className:'phone-frame'},h('main',{className:'ph-content ph-chat'},h('div',{className:'ph-chat-content'},
        h(ParentThreadLink,{parent:{id:'p1',title:long,open:true},seed,onOpen(){}}),
        h('section',{className:'ph-said'},h('div',{className:'ph-msg'},'Reply')),
        h('section',{className:'ph-said','data-seq':'3'},h('div',{className:'ph-msg'},'Goal reply')),
        h(SubThreadLinks,{targets:[{id:'c1',title:'Token reuse test'},{id:'c2',title:long}],onOpen(){}}))))));
      window.ready=true;`),
  };
  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'sub-thread-links-test', configureServer(server) {
    for (const [url, html] of Object.entries(pages)) server.middlewares.use(url, async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml(url, html)); });
  } }] });
  await server.listen();
  const at = `http://localhost:${server.httpServer.address().port}`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const open=async(url,width,height)=>{
        const win=new BrowserWindow({show:false,width,height,webPreferences:{backgroundThrottling:false}});
        win.webContents.on('console-message',(_e,...args)=>console.log(url,...args));
        await win.loadURL(${JSON.stringify(at)}+url); return win;
      };
      const run=(win,fn)=>win.webContents.executeJavaScript('('+fn.toString()+')()');
      const wait=async(win,fn,what)=>{for(let i=0;i<800;i++){if(await run(win,fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out: '+what+' '+await run(win,()=>document.body.innerText.slice(0,800)));};
      try {
        const deck=await open('/links-desktop',900,800);
        await wait(deck,()=>window.ready,'desktop page');
        await run(deck,()=>window.fixture.show('p1'));
        await wait(deck,()=>document.querySelectorAll('.sub-link').length===3,'the parent links');
        const parent=await run(deck,()=>({
          inReply:[...document.querySelectorAll('.bubble.bot[data-seq="1"] .sub-link-title')].map(n=>n.textContent),
          first:document.querySelector('.transcript-content > .sub-links .sub-link-title').textContent,
          before:!!(document.querySelector('.transcript-content > .sub-links').compareDocumentPosition(document.querySelector('[data-seq="0"]'))&Node.DOCUMENT_POSITION_FOLLOWING),
          afterMine:document.querySelector('.human-row[data-seq="2"] + .sub-links .sub-link-title').textContent,
          widths:[...document.querySelectorAll('.sub-link-title')].map(n=>[n.scrollWidth,n.clientWidth]),
          tall:[...document.querySelectorAll('.sub-link')].map(n=>n.getBoundingClientRect().height),
          whole:[...document.querySelectorAll('.sub-link-title')].map(n=>n.scrollWidth<=n.clientWidth+1),
          wide:[...document.querySelectorAll('.sub-link')].every(n=>n.getBoundingClientRect().right<=document.querySelector('.transcript').getBoundingClientRect().right),
        }));
        assert.deepEqual(parent.inReply,['Token reuse test'],'the anchored one is inside the reply it was started from');
        assert.equal(parent.first,'Older one'); assert.equal(parent.before,true,'one with no time sits above the conversation');
        assert.match(parent.afterMine,/^A sub-thread whose title/,'a menu one goes where the thread was when it was started');
        assert.ok(parent.wide&&parent.tall.every(h=>Math.abs(h-parent.tall[0])<0.5),'a long title stays on one line '+JSON.stringify(parent));
        assert.deepEqual(parent.whole,[true,true,false],'only the long title is cut short, also under a reply narrower than its link '+JSON.stringify(parent.widths));
        await run(deck,()=>document.querySelector('.bubble.bot[data-seq="1"] .sub-link').click());
        assert.deepEqual(await run(deck,()=>window.fixture.asked),[{roomId:'c1',messageRef:null}]);

        await run(deck,()=>{window.fixture.asked.length=0;window.fixture.show('c1');});
        await wait(deck,()=>document.querySelector('.sub-links.parent .sub-link-quote'),'the sub-thread link and quote');
        const child=await run(deck,()=>{const box=document.querySelector('.sub-links.parent');return {title:box.querySelector('.sub-link-title').textContent,top:box===box.parentElement.firstElementChild,
          lines:[...box.querySelectorAll('.sub-link-said')].map(n=>n.getBoundingClientRect().height/parseFloat(getComputedStyle(n).lineHeight)),head:!!box.closest('.transcript')};});
        assert.equal(child.title,'Auth refactor, renamed','the title it has now'); assert.ok(child.top&&child.head,'first in the conversation, not in the title area');
        assert.ok(child.lines[0]<1.2&&child.lines[1]>1.5&&child.lines[1]<2.2,'at most two lines each while folded '+JSON.stringify(child));
        const place=()=>{const n=document.querySelector('.transcript');return {over:n.scrollHeight-n.clientHeight,top:n.scrollTop};};
        const folded=await run(deck,place);
        await run(deck,()=>document.querySelector('.sub-link-quote').click());
        await wait(deck,()=>{const n=document.querySelector('.sub-link-quote[aria-expanded="true"] .sub-link-said:last-child');return n&&n.getBoundingClientRect().height>3*parseFloat(getComputedStyle(n).lineHeight);},'the whole reply');
        // It is taller than the pane. The pane was at its end, and must not follow the end past the quote's start.
        await run(deck,()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>setTimeout(done,50)))));
        const opened=await run(deck,place);
        assert.ok(opened.over-folded.over>400&&Math.abs(opened.top-folded.top)<=1,'the quote opens at its start '+JSON.stringify({folded,opened}));
        await run(deck,()=>document.querySelector('.sub-links.parent .sub-link').click());
        assert.deepEqual(await run(deck,()=>window.fixture.asked),[{roomId:'p1',messageRef:'origin:11'}]);

        // What App does with that: the parent opens and outlines the reply, or just opens when it was reverted away.
        await run(deck,()=>window.fixture.show('p1',{citationReveal:{id:'r1',messageRef:'origin:11'}}));
        await wait(deck,()=>document.querySelector('.bubble.bot[data-seq="1"].search-found'),'the outlined reply');
        assert.deepEqual(await run(deck,()=>window.fixture.revealed),[['r1',false]]);
        await run(deck,()=>window.fixture.show('p1',{citationReveal:{id:'r2',messageRef:'origin:99'}}));
        await wait(deck,()=>window.fixture.revealed.length===2,'the missing reply');
        assert.deepEqual(await run(deck,()=>window.fixture.revealed[1]),['r2',false],'no notice about a source');

        // A menu-created sub-thread may follow a runner note, which has no regular bot bubble.
        await run(deck,()=>window.fixture.show('run',{subThreads:[{id:'c4',title:'Review notes',startedAt:1100}]}));
        await wait(deck,()=>document.querySelector('.human-row[data-seq="0"] + .sub-links .sub-link-title')?.textContent==='Review notes','link after a goal start note');

        const phone=await open('/links-phone',393,852);
        await wait(phone,()=>window.ready&&document.querySelectorAll('.sub-link').length===3,'phone page');
        const g=await run(phone,()=>({frame:document.querySelector('.ph-chat-content').getBoundingClientRect().right,
          rows:[...document.querySelectorAll('.sub-link')].map(n=>{const b=n.getBoundingClientRect(),t=n.querySelector('.sub-link-title');return {h:b.height,r:b.right,whole:t.scrollWidth<=t.clientWidth+1,one:t.getBoundingClientRect().height<1.6*parseFloat(getComputedStyle(t).fontSize)};})}));
        assert.ok(g.rows.every(r=>r.h>=44&&r.h<46&&r.r<=g.frame+0.5&&r.one),'phone rows are one line, tall enough to tap and inside the screen '+JSON.stringify(g));
        assert.deepEqual(g.rows.map(r=>r.whole),[false,true,false],'phone: only the long titles are cut short '+JSON.stringify(g));
        const reply=()=>{
          const n=document.querySelector('.ph-said[data-seq="3"]');
          const links=n.nextElementSibling.querySelectorAll('.sub-link');
          return {seen:n.checkVisibility(),found:!!n.querySelector('.ph-msg.search-found'),links:[...links].filter(link=>link.checkVisibility()).length};
        };
        assert.deepEqual(await run(phone,reply),{seen:true,found:false,links:2});
        await run(phone,()=>window.land());
        assert.deepEqual(await run(phone,reply),{seen:true,found:true,links:2},'landing highlights the reply and keeps its links visible');
        app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
});
