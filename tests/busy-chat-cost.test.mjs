import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// A busy chat once kept a whole core at work: every streamed word redrew the
// chat with all its finished replies, and the working line repainted the window
// on every display frame. These are counts, not timings, so they hold on any machine.
const COUNTED = [
  ['/src/ChatPane.tsx', '  const transcriptMounted = useRef(visible);', 'chatDraws'],
  ['/src/Markdown.tsx', '  const inline = (source: string) =>', 'blockDraws'],
];
const counters = {
  name: 'busy-chat-counters', enforce: 'pre',
  transform(code, id) {
    const hit = COUNTED.find(([file]) => id.replaceAll('\\', '/').endsWith(file));
    if (!hit) return;
    const [file, anchor, name] = hit;
    assert.equal(code.split(anchor).length, 2, `${file} still has the line this test counts at`);
    return code.replace(anchor, `  (window as any).${name}++;\n${anchor}`);
  },
};

test('a busy chat redraws only the reply being written, and its working line leaves the page alone', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-busy-chat-'));
  const html = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body style="margin:0"><div id="root" style="height:100vh;display:flex"></div><script type="module">
    window.chatDraws=0;window.blockDraws=0;window.painted=0;window.measured=0;
    const {default:React}=await import('react');const{createRoot}=await import('react-dom/client');
    await import('/src/styles.css');await import('/src/thinkingGlyph.css');
    const{ChatPane}=await import('/src/ChatPane.tsx');const{BrowserView}=await import('/src/BrowserView.tsx');const{getBackend}=await import('/src/backend.ts');
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const reply=n=>'## Case '+n+'\\n\\nI read the **sync** path.\\n\\n- one\\n- two\\n\\n\`\`\`ts\\nrun('+n+');\\n\`\`\`\\n\\nThat is all for '+n+'.';
    const transcript=Array.from({length:40},(_,seq)=>seq%2?{seq,speaker:{kind:'bot',id:'bot'},text:reply(seq),at:1760000000000+seq*60000}:{seq,speaker:{kind:'human'},text:'Look at case '+seq,at:1760000000000+seq*60000});
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:0},changes:[],transcript};
    const listeners=new Set();
    const backend={...await getBackend(),roomCreate:async()=>snapshot,roomState:async()=>({cwd:'/repo',snapshot,active:[],approvals:[],questions:[],mounts:[]}),roomSteps:async()=>null,roomClose:async()=>{},onRoomEvent:async handler=>{listeners.add(handler);return()=>listeners.delete(handler);},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},call:async()=>{throw Error('No git fixture');}};
    const canvas=CanvasRenderingContext2D.prototype,{restore}=canvas;
    canvas.restore=function(){restore.call(this);if(this.canvas.matches('.working-line .thinking-glyph'))window.painted++;};
    window.emit=event=>listeners.forEach(handler=>handler('r',event));
    window.draft=()=>document.querySelector('.bubble.writing .draft-text')?.innerText.trim()??'';
    const rect=Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect=function(){if(this.classList.contains('browser-place'))window.measured++;return rect.call(this);};
    const browser={show:async()=>{},bounds(){},hide:async()=>null,navigate:async()=>{},reload:async()=>{},back:async()=>{},forward:async()=>{},close:async()=>{},onState:()=>()=>{},zoom:()=>1};
    // As the App does: a new link handler every time it redraws.
    const root=createRoot(document.getElementById('root'));
    window.draw=(docked,cycle)=>root.render(React.createElement(React.Fragment,null,React.createElement(ChatPane,{onOpenThreadCitation(){},pane:{id:'r',workspaceId:'w',kind:'chat',title:'Thread'},cwd:'/repo',backend,agents:[],focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[],
      thinkingIndicator:{shape:'sphere',random:false,hex:'#00FF88',cycle}}),docked&&React.createElement('div',{style:{position:'fixed',right:0,top:0,width:200,height:150,display:'flex'}},React.createElement(BrowserView,{pane:'side',url:'http://localhost:3000/',browser,visible:true,onState(){}}))));
    window.draw(false,false);
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error', plugins: [counters, { name: 'busy-chat-fixture', configureServer(s) { s.middlewares.use('/__busy', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__busy', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const{app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1000,height:800,webPreferences:{contextIsolation:true,offscreen:true,backgroundThrottling:false}});
      const run=(fn,...args)=>win.webContents.executeJavaScript('('+fn.toString()+')('+args.map(a=>JSON.stringify(a)).join(',')+')');
      const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
      const wait=async(fn,...args)=>{for(let i=0;i<400;i++){if(await run(fn,...args))return;await sleep(25);}throw Error('Timed out '+fn+' '+await run(()=>document.body.innerText.slice(-600)+' DRAFT '+JSON.stringify(window.draft?.())+document.querySelector('.bubble.writing')?.outerHTML.slice(0,900)));};
      try{
        await win.loadURL(${JSON.stringify(`http://localhost:${server.httpServer.address().port}/__busy`)});
        await wait(()=>window.ready&&document.querySelectorAll('.message-row').length===40&&!document.querySelector('textarea')?.disabled);
        await sleep(500);
        await run(()=>{window.emit({type:'turn_started',id:'bot'});window.emit({type:'delta',id:'bot',text:'Begin. '});});
        await wait(()=>window.draft()==='Begin.'&&!!document.querySelector('.working-line .thinking-glyph'));
        await sleep(300);

        // 1. Words arriving redraw the reply they belong to and nothing else.
        const streamed=await run(async()=>{
          const from={chat:window.chatDraws,block:window.blockDraws},start=performance.now();
          for(let i=0;i<100;i++){window.emit({type:'delta',id:'bot',text:'w'+i+' '});await new Promise(resolve=>setTimeout(resolve,10));}
          await new Promise(resolve=>setTimeout(resolve,200));
          return {chat:window.chatDraws-from.chat,block:window.blockDraws-from.block,seconds:(performance.now()-start)/1000,draft:window.draft(),atEnd:(el=>el.scrollHeight-el.scrollTop-el.clientHeight)(document.querySelector('.transcript'))};
        });
        console.log('streamed',JSON.stringify(streamed));
        const words=Array.from({length:100},(_,i)=>'w'+i).join(' ');
        assert.equal(streamed.draft,'Begin. '+words,'every word shows, in order');
        assert.ok(streamed.atEnd<2,'the chat follows its newest words');
        // The clock beside the working line redraws the chat once a second.
        const ticks=Math.ceil(streamed.seconds)+1;
        assert.ok(streamed.chat<=2*ticks,'100 pieces of text drew the whole chat '+streamed.chat+' times in '+streamed.seconds.toFixed(1)+'s');
        // On those ticks only the 20 code blocks are drawn again, for their buttons.
        assert.ok(streamed.block<=100+streamed.chat*25,'100 pieces of text drew '+streamed.block+' blocks');

        // 2. Another event takes the held words into the chat, once, before itself.
        await run(()=>{window.emit({type:'delta',id:'bot',text:'tail '});window.emit({type:'activity',id:'bot',text:'Reading notes'});window.emit({type:'delta',id:'bot',text:'after'});});
        await wait(draft=>window.draft()===draft,'Begin. '+words+' tail after');
        await wait(()=>/writing/i.test(document.querySelector('.working-line [role=status]')?.textContent??''));
        await run(()=>window.emit({type:'activity',id:'bot',text:'Reading notes'}));
        await wait(()=>!/writing/i.test(document.querySelector('.working-line [role=status]')?.textContent??'writing'));
        await run(()=>window.emit({type:'delta',id:'bot',text:' again'}));
        await wait(()=>/writing/i.test(document.querySelector('.working-line [role=status]')?.textContent??''));

        // The App redrawing around the chat leaves its finished messages alone.
        const redrawn=await run(async()=>{const from=[window.chatDraws,window.blockDraws];window.draw(false,false);await new Promise(resolve=>setTimeout(resolve,100));return [window.chatDraws-from[0],window.blockDraws-from[1]];});
        assert.ok(redrawn[0]>=1&&redrawn[1]<=redrawn[0]*25,'only code blocks draw again: '+redrawn);

        // 3. Nothing beside the reply repaints the page at the display's own rate.
        const moving=await run(()=>document.getAnimations().filter(a=>a.effect.target.closest('.bot-row')?.querySelector('.working-line')).map(a=>({name:a.animationName,loops:a.effect.getTiming().iterations===Infinity,props:[...new Set(a.effect.getKeyframes().flatMap(k=>Object.keys(k)))].filter(k=>!['offset','computedOffset','easing','composite'].includes(k))})));
        assert.ok(moving.some(a=>a.name==='identicon-shimmer'),JSON.stringify(moving));
        for(const animation of moving.filter(a=>a.loops))for(const prop of animation.props)assert.ok(['transform','opacity'].includes(prop),animation.name+' animates '+prop+', which repaints the page on every frame');

        // 4. The light still passes over the words, and holds its place when the state changes.
        const sweep=()=>run(()=>parseFloat(getComputedStyle(document.querySelector('.working-line .lc-phrase')).backgroundPositionX));
        const gone=(from,to)=>((from-to)%100+100)%100;
        let before=await sweep();await sleep(500);let after=await sweep();
        assert.ok(gone(before,after)>10&&gone(before,after)<40,'half a second is about 15% of a pass: '+before+' to '+after);
        before=after;
        await run(()=>window.emit({type:'plan_changed',on:true}));
        await sleep(500);after=await sweep();
        assert.ok(gone(before,after)>10&&gone(before,after)<40,'new words carry on where the light was: '+before+' to '+after);
        await run(()=>window.emit({type:'plan_changed',on:false}));

        // 5. The particle rests between frames, and stops when nobody can see it.
        const rate=async()=>{const from=await run(()=>[window.painted,performance.now()]);await sleep(1500);const to=await run(()=>[window.painted,performance.now()]);return (to[0]-from[0])/((to[1]-from[1])/1000);};
        const seen=await rate();
        assert.ok(seen>5&&seen<=42,'the particle draws about 30 times a second, not every display frame: '+seen.toFixed(1));
        await run(()=>{const el=document.querySelector('.transcript');el.dispatchEvent(new WheelEvent('wheel',{deltaY:-500,bubbles:true}));el.scrollTop=0;});
        await sleep(400);
        assert.ok(await rate()<1,'a particle scrolled out of view does not draw');
        await run(()=>{const el=document.querySelector('.transcript');el.scrollTop=el.scrollHeight;});
        await sleep(400);
        assert.ok(await rate()>5,'and draws again when it is back');

        // 6. A docked browser measures itself on its own second, not with every frame of the light.
        for(const cycle of [false,true]){
          await run(cycle=>window.draw(true,cycle),cycle);await sleep(600);
          const wakes=await run(async()=>{let lit=0;const watch=new MutationObserver(all=>lit+=all.length);watch.observe(document.querySelector('.working-line .lc'),{attributes:true,attributeFilter:['style']});const from=window.measured;await new Promise(resolve=>setTimeout(resolve,2000));watch.disconnect();return {lit,measured:window.measured-from};});
          assert.ok(wakes.lit>20,'the light is moving: '+wakes.lit);
          assert.ok(wakes.measured>0&&wakes.measured<=14,'the browser measured itself '+wakes.measured+' times in two seconds');
        }
        await run(()=>window.draw(false,false));

        // 7. The finished reply replaces the draft.
        await run(()=>window.emit({type:'message_added',message:{seq:40,speaker:{kind:'bot',id:'bot'},text:'Finished reply.'}}));
        await wait(()=>!document.querySelector('.bubble.writing')&&document.querySelectorAll('.message-row').length===41);
        console.log('A busy chat stays cheap');app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 90000 });
    assert.equal(result.code, 0, result.output);
    assert.match(result.output, /A busy chat stays cheap/);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
