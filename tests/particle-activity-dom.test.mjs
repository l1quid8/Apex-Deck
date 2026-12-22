import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The real ChatPane, taken through one live turn. The particle is one canvas for
// the whole turn: only the words beside it change, and it holds its frame while
// the agent waits for an answer.
test('desktop keeps one particle through every working state', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-particle-activity-'));
  const html = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body style="margin:0"><div id="root" style="height:100vh;display:flex"></div><script type="module">
    import React from 'react';import{createRoot}from'react-dom/client';
    import '/src/styles.css';import '/src/thinkingGlyph.css';
    import{ChatPane}from'/src/ChatPane.tsx';import{getBackend}from'/src/backend.ts';
    const PHRASES=['Counting pixels…','Untangling margins…'];
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:0},changes:[],transcript:[{seq:0,speaker:{kind:'human'},text:'Fix it',timestamp:0}]};
    const listeners=new Set();
    const backend={...await getBackend(),roomCreate:async()=>snapshot,roomState:async()=>({cwd:'/repo',snapshot,active:[],approvals:[],questions:[],mounts:[]}),roomSteps:async()=>null,roomClose:async()=>{},onRoomEvent:async handler=>{listeners.add(handler);return()=>listeners.delete(handler);},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},call:async()=>{throw Error('No git fixture');}};
    // Each painted frame as the dots it drew. Reading the pixels back instead is
    // slow enough without a GPU to stall the whole run.
    window.painted=0;window.recent=[];
    const canvas=CanvasRenderingContext2D.prototype,{save,arc,restore}=canvas;let dots='';
    canvas.save=function(){dots='';return save.call(this);};
    canvas.arc=function(x,y,...rest){dots+=x.toFixed(2)+','+y.toFixed(2)+' ';return arc.call(this,x,y,...rest);};
    canvas.restore=function(){restore.call(this);if(this.canvas.matches('.working-line .thinking-glyph')){window.painted++;window.recent=[window.recent.at(-1),dots];}};
    window.emit=event=>listeners.forEach(handler=>handler('r',event));
    window.line=()=>{
      const line=document.querySelector('.working-line');
      const box=selector=>line.querySelector(selector).getBoundingClientRect();
      const label=line.querySelector('.lc-phrase');
      return {
        sameGlyph:!!window.glyph&&line.querySelector('.thinking-glyph')===window.glyph,
        glyphs:line.querySelectorAll('.thinking-glyph').length,
        old:line.querySelectorAll('.lc-mover,.working-dots').length,
        words:label?.textContent,
        amber:!!label&&getComputedStyle(label).getPropertyValue('--lc-shine-base')===getComputedStyle(label).getPropertyValue('--warn'),
        statuses:[...line.parentElement.querySelectorAll('.working-line[role=status],.working-line [role=status]')].map(node=>node.textContent),
        // The right edge: a tenth second adds a digit, which grows to the left.
        time:box('.working-time').right,stop:box('.bubble-stop').left,
        // Without the divider that a reply above the line adds.
        height:parseFloat(getComputedStyle(line).height),
        bubble:line.closest('.bubble').getBoundingClientRect().width,
      };
    };
    window.PHRASES=PHRASES;
    createRoot(document.getElementById('root')).render(React.createElement(ChatPane,{pane:{id:'r',workspaceId:'w',kind:'chat',title:'Thread'},cwd:'/repo',backend,agents:[],focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[],
      thinkingIndicator:{shape:'sphere',random:true,hex:'#00FF88',cycle:false},workingPhrases:PHRASES}));
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'particle-activity-fixture', configureServer(s) { s.middlewares.use('/__particles', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__particles', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const{app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');const fs=require('node:fs');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1000,height:800,webPreferences:{contextIsolation:true,offscreen:true,backgroundThrottling:false}});
      const run=(fn,...args)=>win.webContents.executeJavaScript('('+fn.toString()+')('+args.map(a=>JSON.stringify(a)).join(',')+')');
      const wait=async(fn,...args)=>{for(let i=0;i<400;i++){if(await run(fn,...args))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+fn+' '+await run(()=>document.querySelector('.working-line')?.outerHTML??document.body.innerText));};
      const settle=()=>run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true)))));
      const words=text=>wait(text=>document.querySelector('.working-line .lc-phrase')?.textContent===text,text);
      const moving=async()=>{const from=await run(()=>window.painted);await wait(from=>window.painted>from+3,from);};
      const shot=async name=>{if(process.env.APEX_PARTICLE_SHOTS)fs.writeFileSync(process.env.APEX_PARTICLE_SHOTS+'/desktop-'+name+'.png',(await win.webContents.capturePage()).toPNG());};
      try{
        await win.loadURL(${JSON.stringify(`http://localhost:${server.httpServer.address().port}/__particles`)});
        await wait(()=>window.ready&&!!document.querySelector('.transcript, .bot-row, textarea')&&!document.querySelector('textarea')?.disabled);
        for(const width of [1000,430,360]){
          win.setContentSize(width,800);
          await wait(width=>innerWidth===width,width);
          await run(()=>window.emit({type:'turn_started',id:'bot'}));
          await wait(()=>!!document.querySelector('.working-line .thinking-glyph'));
          await run(()=>{window.glyph=document.querySelector('.working-line .thinking-glyph');});
          await moving();
          const start=await run(()=>window.line());
          assert.ok((await run(()=>window.PHRASES)).includes(start.words),'ordinary work rotates the phrases: '+start.words);
          assert.deepEqual(start.statuses,['Thinking']);
          await shot(width+'-thinking');

          const check=async(label,edges=['time','stop','height','bubble'])=>{
            await words(label);await settle();
            console.log(width+'px '+label);
            const now=await run(()=>window.line());
            assert.equal(now.sameGlyph,true,width+'px '+label+': the same canvas stays on screen');
            assert.equal(now.glyphs,1,label);
            assert.equal(now.old,0,label+': no v1 companion or dots');
            assert.equal(now.amber,label==='Waiting for you',label+': only waiting on a person turns amber');
            assert.deepEqual(now.statuses,[label],label+': announced once, with the real label');
            for(const edge of edges)assert.ok(Math.abs(now[edge]-start[edge])<0.5,width+'px '+label+' moved '+edge+': '+start[edge]+' -> '+now[edge]);
            await shot(width+'-'+label.toLowerCase().replace(/[^a-z]+/g,'-'));
            return now;
          };
          await run(()=>window.emit({type:'delta',id:'bot',text:'Here is'}));
          await check('Writing');await moving();
          await run(()=>window.emit({type:'activity',id:'bot',text:'Reading notes'}));
          await check('Reading notes');await moving();
          await run(()=>window.emit({type:'plan_changed',on:true}));
          await check('Planning');await moving();

          await run(()=>window.emit({type:'approval_requested',id:'bot',request:'q1',action:{kind:'command',title:'Run a command',detail:'ls'}}));
          await words('Waiting for you');await settle();
          const held=await run(()=>window.painted);
          await new Promise(resolve=>setTimeout(resolve,250));
          assert.equal(await run(()=>window.painted),held,'the particle holds still while it waits');
          assert.equal(await run(()=>window.recent[1].length>0&&window.recent[0]===window.recent[1]),true,'it holds the frame it had instead of jumping back to the first');
          // The approval card widens the reply, so only the line's height has to hold.
          await check('Waiting for you',['height']);

          await run(()=>window.emit({type:'approval_resolved',id:'bot',request:'q1',approved:true}));
          await check('Planning');await moving();
          await run(()=>window.emit({type:'plan_changed',on:false}));

          // A live work list: back to phrases, with no second spinner beside the particle.
          await run(()=>window.emit({type:'work_step',id:'bot',step:{key:'s1',parent:null,kind:'read',label:'Reading styles',folder:null,detail:'',output:'',status:'running',exit_code:null,duration_ms:null}}));
          await wait(()=>!!document.querySelector('.work-steps-window .work-steps-spinner')&&document.querySelector('.working-line .lc').dataset.mode==='full');
          assert.deepEqual(await run(()=>{const spinner=getComputedStyle(document.querySelector('.work-steps-window .work-steps-spinner'));const line=window.line();return [line.sameGlyph,line.glyphs,spinner.animationName,spinner.width];}),[true,1,'none','5px']);
          await moving();
          await run(()=>window.emit({type:'participant_idle',id:'bot'}));
          await wait(()=>!document.querySelector('.working-line'));
        }
        console.log('One particle through every state');app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 90000 });
    assert.equal(result.code, 0, result.output);
    assert.match(result.output, /One particle through every state/);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
