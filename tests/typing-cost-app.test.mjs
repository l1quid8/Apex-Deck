import test from 'node:test';
import assert from 'node:assert/strict';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

// Counts redraws of whole parts of the app, not timings, so it holds on any machine.
const once = (code, from, to) => {
  assert.equal(code.split(from).length, 2, `the source still has: ${from}`);
  return code.replace(from, to);
};
const probe = {
  name: 'app-typing-probe', enforce: 'pre',
  transform(code, id) {
    const file = id.replaceAll('\\', '/');
    if (file.endsWith('/src/ChatPane.tsx')) return once(code, '  const transcriptMounted = useRef(visible);', '  (window as any).paneDraws = ((window as any).paneDraws ?? 0) + 1;\n  const transcriptMounted = useRef(visible);');
    // The browser preview has no host, so it can neither list nor open a talk-only chat. This test puts one in.
    if (file.endsWith('/src/backend.ts')) return once(code, 'call: async (...request) => {', `call: async (...request: any[]): Promise<any> => {
      if (request[0] === "room_state") return { cwd: "", active: [], approvals: [], questions: [], mounts: [], snapshot: { options: { policy: "mention", max_bot_hops: 0 }, changes: [], transcript: [],
        participants: [{ id: "bot", display_name: "Bot", persona: "", access: "read", effort: null, backend: { kind: "scripted", lines: ["[pass]"] } }] } };`);
    if (!file.endsWith('/src/App.tsx')) return;
    code = once(code, 'const multiDraft = useMultiDraft();', 'const multiDraft = useMultiDraft(); (window as any).multiDraft = multiDraft; (window as any).appDraws = ((window as any).appDraws ?? 0) + 1;');
    return once(code, 'const openChatRow = openChat ?', '(window as any).openChat = setOpenChat; const openChatRow = openChat?.room === "talk" ? { hostId: "local", id: "talk", title: "Talk", kind: "chat", profiles: {} } as any : openChat ?');
  },
};

test('a key redraws neither the threads around a message to several, nor the app around a talk-only chat', { timeout: 120000 }, async () => {
  await withAppearanceApp('typing-app', String.raw`
    const ids=Array.from({length:4},(_,i)=>'many-'+i);
    const panes=ids.map((id,i)=>({id,workspaceId:'w',kind:'chat',title:'Thread '+i,sample:true}));
    const session={version:1,workspaces:[{id:'w',name:'Sample',path:''}],panes,profiles:[],profileRevision:0,activeWorkspace:'w',focusedPane:ids[0],section:'threads',arrangements:{':threads':{mode:'grid',order:ids,zoom:0,focusShare:.58}},rightPanel:{open:false,tabs:[],active:'dashboard'},canvasVersion:1};
    await win.loadURL(new URL('/branding/mark.svg',win.webContents.getURL()).href);
    await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+')');
    await load(); await until('document.querySelectorAll(".pane-map-slot textarea, .pane-map-slot .transcript").length>=4','the threads');
    for(const i of [1,2]) await run('document.querySelector("[data-pane-id=many-'+i+'] .pane-head").dispatchEvent(new MouseEvent("mousedown",{bubbles:true,button:0,metaKey:true,ctrlKey:true}))');
    await until('!!document.querySelector(".composer-dock .rich-draft-editor")','the message to several threads');
    await sleep(1200);
    // The catch-up after typing waits here until the test lets it go, however slow the machine is.
    await run('(()=>{const later=window.setTimeout.bind(window),forget=window.clearTimeout.bind(window),held=new Map();let next=-1;window.setTimeout=(fn,ms,...args)=>{if(ms===200){held.set(next,fn);return next--;}return later(fn,ms,...args);};window.clearTimeout=id=>{if(!held.delete(id))forget(id);};window.release=()=>{const all=[...held.values()];held.clear();all.forEach(fn=>fn());};})()');
    // Each key is its own redraw of the app, and only one.
    const typed=await run('(async()=>{const d=window.multiDraft,start=d.current().doc,app=window.appDraws,pane=window.paneDraws;for(let i=1;i<=15;i++){d.setDoc(start.map((line,n)=>n?line:[...line,{kind:"text",text:" "+"x".repeat(i)}]));await new Promise(r=>setTimeout(r,20));}return {app:window.appDraws-app,pane:window.paneDraws-pane}})()');
    console.log('several',JSON.stringify(typed));
    assert.ok(typed.app>=15&&typed.app<=20,'the app follows each key once: '+typed.app);
    assert.ok(typed.pane<=8,'15 keys redrew threads '+typed.pane+' times');
    const from=await run('(()=>{const from=window.paneDraws;window.release();return from})()'); await until('window.paneDraws>='+(from+4),'the threads catch up after the typing');

    await run('window.multiDraft.take();window.openChat({hostId:"local",room:"talk"})');
    const box='document.querySelector(".talk-only-pane textarea")';
    await until('!!'+box+'&&!'+box+'.disabled','the talk-only chat');
    await sleep(1200);
    const talk=await run('(async()=>{const box='+box+',write=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set,app=window.appDraws;for(let i=0;i<15;i++){write.call(box,box.value+"x");box.dispatchEvent(new InputEvent("input",{bubbles:true}));await new Promise(r=>setTimeout(r,20));}return {app:window.appDraws-app,text:box.value}})()');
    console.log('talk',JSON.stringify(talk));
    assert.equal(talk.text,'x'.repeat(15));
    assert.ok(talk.app<=5,'15 keys redrew the whole app '+talk.app+' times');
    // The words are still there when the chat is opened again.
    await run('window.openChat(null)'); await until('!'+box,'the chat to close');
    await run('window.openChat({hostId:"local",room:"talk"})'); await until('!!'+box,'the chat again');
    assert.equal(await run(box+'.value'),'x'.repeat(15));
  `, { width: 1512, height: 945, plugins: [probe] });
});
