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
    const anchor = '          const renderEntry = () => {';
    assert.equal(code.split(anchor).length, 2, 'ChatPane still has the line this test counts at');
    return code.replace(anchor, `          (window as any).drawn++;\n${anchor}`);
  },
};

test('typing leaves the finished messages of a long thread alone', { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-typing-'));
  const html = `<!doctype html><html><body style="margin:0"><div id="root" style="height:100vh;display:flex"></div><script type="module">
    window.drawn=0;window.asked=0;
    const {default:React}=await import('react');const{createRoot}=await import('react-dom/client');
    await import('/src/styles.css');
    const{ChatPane}=await import('/src/ChatPane.tsx');const{getBackend}=await import('/src/backend.ts');
    const bot={id:'bot',display_name:'Bot',persona:'',access:'read',effort:null,backend:{kind:'scripted',lines:['[pass]']}};
    const transcript=Array.from({length:200},(_,seq)=>({seq,speaker:seq%2?{kind:'bot',id:'bot'}:{kind:'human'},text:'Message **'+seq+'**',at:1760000000000+seq*60000}));
    const snapshot={participants:[bot],options:{policy:'mention',max_bot_hops:0},changes:[],transcript};
    const listeners=new Set();
    const backend={...await getBackend(),roomCreate:async()=>snapshot,roomState:async()=>({cwd:'/repo',snapshot,active:[],approvals:[],questions:[],mounts:[]}),roomTargets:async()=>{window.asked++;return ['bot'];},roomSteps:async()=>null,roomClose:async()=>{},onRoomEvent:async handler=>{listeners.add(handler);return()=>listeners.delete(handler);},onPtyData:async()=>()=>{},onPtyExit:async()=>()=>{},call:async()=>{throw Error('No git fixture');}};
    window.emit=event=>listeners.forEach(handler=>handler('r',event));
    window.field=()=>document.querySelector('textarea[aria-label="Message the room"]');
    const write=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set;
    window.key=text=>{const box=window.field();write.call(box,box.value+text);box.dispatchEvent(new InputEvent('input',{bubbles:true,data:text,inputType:'insertText'}));};
    // Keys that come faster than the window can catch up: nothing but promises runs between them.
    window.settled=async()=>{for(let i=0;i<20;i++)await null;};
    const root=createRoot(document.getElementById('root'));
    const props={pane:{id:'r',workspaceId:'w',kind:'chat',title:'Thread'},cwd:'/repo',backend,agents:[],focused:true,onActivity(){},profiles:[],onProfilesChange(){},disabledProviders:[]};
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

        // 1. Fifty keys in a row draw none of the 200 messages.
        const typed=await run(async()=>{
          const from=[window.drawn,window.asked];
          for(let i=0;i<50;i++){window.key(String(i%10));await window.settled();}
          return {total:window.drawn,drawn:window.drawn-from[0],asked:window.asked-from[1],text:window.field().value};
        });
        console.log('typed',JSON.stringify(typed));
        assert.equal(typed.text,'0123456789'.repeat(5),'every key shows');
        assert.ok(typed.asked>=50,'each key still checks who gets the message: '+typed.asked);
        assert.equal(typed.drawn,0,'50 keys drew '+typed.drawn+' messages');

        // 2. Once the typing stops the messages catch up together, not once a key.
        const caughtUp=await run(async from=>{await new Promise(resolve=>setTimeout(resolve,600));return window.drawn-from;},typed.total);
        assert.ok(caughtUp>=200&&caughtUp<=600,'the messages were drawn '+caughtUp/200+' times after 50 keys');

        // 3. A message that lands together with a key shows with it.
        const landed=await run(async()=>{
          window.emit({type:'message_added',message:{seq:200,speaker:{kind:'bot',id:'bot'},text:'Landed while typing.',at:Date.now()}});
          window.key('!');await window.settled();
          return {rows:document.querySelectorAll('.message-row').length,last:[...document.querySelectorAll('.message-row')].at(-1).innerText,atEnd:(el=>el.scrollHeight-el.scrollTop-el.clientHeight)(document.querySelector('.transcript'))};
        });
        assert.equal(landed.rows,201);assert.match(landed.last,/Landed while typing/);
        assert.ok(landed.atEnd<2,'the chat follows it');

        // 4. Anything else on a message still answers a click at once, also right after a key.
        const opened=await run(async()=>{
          window.key('?');
          const more=document.querySelector('[data-message-more="200"]');more.click();
          for(let i=0;i<100&&more.getAttribute('aria-expanded')!=='true';i++)await new Promise(resolve=>setTimeout(resolve,10));
          return more.getAttribute('aria-expanded');
        });
        assert.equal(opened,'true');
        assert.equal(await run(()=>window.field().value.slice(-2)),'!?');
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
