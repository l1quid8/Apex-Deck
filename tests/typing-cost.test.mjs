import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// Typing once froze a window with long threads open: every key drew every
// finished message again, twice, before the window could show the key. These are
// counts of messages drawn, not timings, so they hold on any machine.
const counter = {
  name: 'typing-counter', enforce: 'pre',
  transform(code, id) {
    if (!id.replaceAll('\\', '/').endsWith('/src/ChatPane.tsx')) return;
    for (const [anchor, name] of [['          const renderEntry = () => {', 'drawn'], ['  const transcriptMounted = useRef(visible);', 'chatDraws']]) {
      assert.equal(code.split(anchor).length, 2, 'ChatPane still has the line this test counts at');
      code = code.replace(anchor, `  (window as any).${name}++;\n${anchor}`);
    }
    return code;
  },
};

test('typing leaves the finished messages of a long thread alone', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-typing-'));
  const html = `<!doctype html><html><body style="margin:0"><div class="pane-head"><span id="counts"></span></div><div id="root" style="height:90vh;display:flex"></div><script type="module">
    window.drawn=0;window.chatDraws=0;window.asked=0;
    // The catch-up after typing waits here until the test lets it go, so what shows
    // before it did not need it. The chat's own slow polls stay out of the counts.
    const later=window.setTimeout.bind(window),every=window.setInterval.bind(window),held=new Map();let nextHeld=-1;
    window.setTimeout=(fn,ms,...args)=>{if(ms===200){held.set(nextHeld,fn);return nextHeld--;}return ms===5000?0:later(fn,ms,...args);};
    window.setInterval=(fn,ms,...args)=>ms>=5000?0:every(fn,ms,...args);
    const forget=window.clearTimeout.bind(window);window.clearTimeout=id=>{if(!held.delete(id))forget(id);};
    window.waiting=()=>held.size;
    window.release=()=>{const all=[...held.values()];held.clear();all.forEach(fn=>fn());};
    window.pause=(ms=0)=>new Promise(resolve=>later(resolve,ms));
    const {default:React}=await import('react');const{createRoot}=await import('react-dom/client');
    await import('/src/styles.css');
    const{ChatPane}=await import('/src/ChatPane.tsx');const{getBackend}=await import('/src/backend.ts');
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const transcript=Array.from({length:200},(_,seq)=>({seq,speaker:seq%2?{kind:'bot',id:'bot'}:{kind:'human'},text:'Message **'+seq+'**',at:1760000000000+seq*60000}));
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:0},changes:[],transcript};
    const listeners=new Set();
    const backend={...await getBackend(),roomCreate:async()=>snapshot,roomState:async()=>({cwd:'/repo',snapshot,active:[],approvals:[],questions:[],mounts:[]}),roomTargets:async()=>{window.asked++;return ['bot'];},roomSteps:async()=>null,roomClose:async()=>{},onRoomEvent:async handler=>{listeners.add(handler);return()=>listeners.delete(handler);},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},demo:false,call:async command=>{if(command==='room_reply_decision')return {mode:'next_steps',replySeq:199,checkout:null,decision:null};if(command==='room_git_status')return {root:'/repo',head:'a'.repeat(40),tree:'',branch:'fix/x',target:'main',targetHead:null,ahead:0,behind:0,files:[],checksPassed:false,clean:true,workflow:{head:'a'.repeat(40),repo:'example/deck',branch:'fix/x',root:'/repo',generation:1,phase:'ready',builder:'bot',builder_model:'',reviewer:null,pr:null,detail:'',pushed:true,fix_requested:false,receipt_seq:199}};throw Error('Not in this fixture: '+command);}};
    window.emit=event=>listeners.forEach(handler=>handler('r',event));
    window.field=()=>document.querySelector('textarea[aria-label="Message the room"]');
    const write=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set;
    window.replace=text=>{const box=window.field();write.call(box,text);box.dispatchEvent(new InputEvent('input',{bubbles:true,data:text,inputType:'insertText'}));};
    window.key=text=>window.replace(window.field().value+text);
    window.bot=bot;
    window.enter=()=>window.field().dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true}));
    // React's work so far, without the held catch-up.
    window.settled=async()=>{for(let i=0;i<4;i++)await window.pause();};
    const root=createRoot(document.getElementById('root'));
    const props={pane:{id:'r',workspaceId:'w',kind:'chat',title:'Thread'},cwd:'/repo',countsSlot:document.getElementById('counts'),backend,agents:[],focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[]};
    window.draw=()=>root.render(React.createElement(ChatPane,{...props}));
    window.draw();
    window.ready=true;
  </script></body></html>`;
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error', plugins: [counter, { name: 'typing-fixture', configureServer(s) { s.middlewares.use('/__typing', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__typing', html)); }); } }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const{app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1000,height:800,webPreferences:{contextIsolation:true,offscreen:true,backgroundThrottling:false}});
      const run=(fn,...args)=>win.webContents.executeJavaScript('('+fn.toString()+')('+args.map(a=>JSON.stringify(a)).join(',')+')');
      const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
      const wait=async(fn,...args)=>{for(let i=0;i<400;i++){if(await run(fn,...args))return;await sleep(25);}throw Error('Timed out '+fn+' '+await run(()=>document.body.innerText.slice(-600)));};
      try{
        await win.loadURL(${JSON.stringify(`http://localhost:${server.httpServer.address().port}/__typing`)});
        await wait(()=>window.ready&&document.querySelectorAll('.message-row').length===200&&window.field()&&!window.field().disabled);
        await sleep(500);

        await run(async()=>{window.release();await window.pause(300);});

        // 1. Fifty keys, each with its answer to who gets the message, draw none of the 200 messages.
        const typed=await run(async()=>{
          const from=[window.drawn,window.chatDraws,window.asked];
          for(let i=0;i<50;i++){window.key(String(i%10));await window.settled();}
          return {drawn:window.drawn-from[0],chat:window.chatDraws-from[1],asked:window.asked-from[2],text:window.field().value,waiting:window.waiting()};
        });
        console.log('typed',JSON.stringify(typed));
        assert.equal(typed.text,'0123456789'.repeat(5),'every key shows');
        assert.ok(typed.asked>=50,'each key still checks who gets the message: '+typed.asked);
        assert.ok(typed.chat>=100,'the chat redrew for each key and for each answer: '+typed.chat);
        assert.equal(typed.drawn,0,'50 keys drew '+typed.drawn+' messages');

        // 2. Once the typing rests the messages are drawn again, one time for all of it.
        assert.ok(typed.waiting>=1,'the catch-up waits for a rest');
        const caughtUp=await run(async()=>{const from=window.drawn;window.release();await window.pause(300);return window.drawn-from;});
        assert.equal(caughtUp,200,'the messages were drawn '+caughtUp/200+' times after 50 keys');

        // 3. What changes in the very redraw of a key shows in it: a new message, and a change that adds none.
        const landed=await run(()=>{
          const from=window.chatDraws;
          window.emit({type:'message_added',message:{seq:200,speaker:{kind:'human'},text:'Landed while typing.',at:Date.now()}});
          window.key('!');
          return {draws:window.chatDraws-from,rows:document.querySelectorAll('.message-row').length,last:[...document.querySelectorAll('.message-row')].at(-1).innerText,atEnd:(el=>el.scrollHeight-el.scrollTop-el.clientHeight)(document.querySelector('.transcript'))};
        });
        console.log('landed',JSON.stringify(landed));
        assert.equal(landed.draws,1,'one redraw for both');
        assert.equal(landed.rows,201);assert.match(landed.last,/Landed while typing/);
        assert.ok(landed.atEnd<2,'the chat follows it');
        const renamed=await run(async()=>{
          await window.settled();
          const from=window.chatDraws;
          window.emit({type:'participant_changed',participant:{...window.bot,display_name:'Renamed'}});
          window.key('?');
          return {draws:window.chatDraws-from,name:document.querySelector('.bubble.bot[data-seq="199"]').innerText};
        });
        assert.equal(renamed.draws,1,'one redraw for both');
        assert.match(renamed.name,/Renamed/,'a finished reply shows the new name with the key');

        // 4. A click on a message answers at once after a key, with the catch-up still held.
        const opened=await run(async()=>{
          window.key('.');
          const more=document.querySelector('[data-message-more="199"]');more.click();await window.settled();
          return {open:more.getAttribute('aria-expanded'),waiting:window.waiting()};
        });
        assert.equal(opened.open,'true');assert.ok(opened.waiting>=1);
        assert.equal(await run(()=>window.field().value.slice(-3)),'!?.');

        // 5. A suggested next step goes in the box once, however fast the second click comes.
        await run(async()=>{window.emit({type:'message_added',message:{seq:201,speaker:{kind:'bot',id:'bot'},text:'Done.',at:Date.now()}});window.emit({type:'next_steps',id:'bot',steps:[{label:'Measure',prompt:'Measure it again'}],pending:false});await window.settled();});
        await wait(()=>!!document.querySelector('.reply-next-step'));
        const filled=await run(async()=>{
          const before=window.field().value,step=()=>document.querySelector('.reply-next-step');
          step().click();await window.settled();
          const left=document.querySelectorAll('.reply-next-step').length;
          step()?.click();await window.settled();
          return {added:window.field().value.slice(before.length),left};
        });
        assert.deepEqual(filled,{added:' Measure it again',left:0});

        // 6. /diff opens its card under the reply at once, not when a later message is being written.
        await wait(()=>/^0/.test(document.querySelector('.git-changes-trigger')?.textContent??''));
        const card=await run(async()=>{
          const box=window.field();
          box.focus();window.replace('/diff');await window.settled();
          window.enter();await window.settled();
          return {text:window.field().value,slot:!!document.querySelector('.bubble.bot[data-seq="199"] .git-changes-slot')};
        });
        assert.deepEqual(card,{text:'',slot:true});
        console.log('Typing stays cheap');app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 90000 });
    assert.equal(result.code, 0, result.output);
    assert.match(result.output, /Typing stays cheap/);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});

test('no style rule hangs the whole page on what is somewhere inside it', () => {
  const sheets = fs.readdirSync('src', { recursive: true }).filter((name) => String(name).endsWith('.css'));
  assert.ok(sheets.length > 10);
  // The browser checks such a rule by walking every element, at every key and every change.
  const found = sheets.filter((name) => /(?<![\w-])(?:html|:root|body)(?:\[[^\]]*\]|[.#][\w-]+)*:has\(/.test(fs.readFileSync(path.join('src', String(name)), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')));
  assert.deepEqual(found, []);
});
