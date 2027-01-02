import test from 'node:test';
import assert from 'node:assert/strict';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

const once = (code, from, to) => {
  assert.equal(code.split(from).length, 2, `the source still has: ${from}`);
  return code.replace(from, to);
};
// The browser preview has no files and no talk-only chat, so this puts one of each in.
const probe = {
  name: 'unsaved-files-probe', enforce: 'pre',
  transform(code, id) {
    const file = id.replaceAll('\\', '/');
    if (file.endsWith('/src/backend.ts')) {
      code = once(code, 'listFolder: async () => { throw new Error("folders cannot be listed in the browser demo"); },',
        'listFolder: async (path) => ({ path: path ?? "/sample", parent: null, folders: [], files: ["notes.txt"], truncated: false }),');
      code = once(code, `fileRead: async () => { throw new Error("Files can't be read in the browser demo"); },`,
        'fileRead: async () => ({ kind: "text", text: "saved words", size: 11, truncated: false, version: "1" }),');
      return once(code, 'call: async (...request) => {', `call: async (...request: any[]): Promise<any> => {
        if (request[0] === "room_state") return { cwd: "", active: [], approvals: [], questions: [], mounts: [], snapshot: { options: { policy: "mention", max_bot_hops: 0 }, changes: [], transcript: [],
          participants: [{ id: "bot", display_name: "Bot", persona: "", access: "read", effort: null, backend: { kind: "scripted", lines: ["[pass]"] } }] } };`);
    }
    if (file.endsWith('/src/App.tsx')) return once(code, 'const openChatRow = openChat ?', '(window as any).openChat = setOpenChat; const openChatRow = openChat?.room === "talk" ? { hostId: "local", id: "talk", title: "Talk", kind: "chat", profiles: {} } as any : openChat ?');
  },
};

/** The real app with unsaved words typed into notes.txt in the Files tab, and a stand-in for pop-out windows. */
const SETUP = String.raw`
  const session={version:1,workspaces:[{id:'w',name:'Sample',path:'/sample'}],panes:[{id:'a',workspaceId:'w',kind:'chat',title:'Thread',sample:true}],profiles:[],profileRevision:0,activeWorkspace:'w',focusedPane:'a',section:'threads',arrangements:{},canvasVersion:1};
  const layout={open:true,full:false,tabs:[{id:'files',kind:'files'},{id:'terminal',kind:'terminal'}],active:'files'};
  await win.loadURL(new URL('/branding/mark.svg',win.webContents.getURL()).href);
  await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+');localStorage.setItem("apex-deck.right-panel.v1",'+JSON.stringify(JSON.stringify(layout))+')');
  await load();
  await run('(()=>{window.opened=[];window.failOpen=false;window.apexDeck={popout:{open:async s=>{if(window.failOpen)throw new Error("No window");window.opened.push(s.id);return {token:"t"+window.opened.length}},close:async()=>{},update:async()=>{},onClosed:()=>()=>{},onAction:()=>()=>{}}}})()');
  const q=s=>'document.querySelector('+JSON.stringify(s)+')';
  const has=s=>run('!!'+q(s));
  const click=async s=>{await until('!!'+q(s),s);await run(q(s)+'.click()');await frame();};
  const file='[data-file-path="/sample/notes.txt"]',editor='.file-edit-session .cm-content';
  const text=()=>run(q(editor)+'?.textContent');
  const edit=async()=>{await click(file);await click('[aria-label="Edit file"]');await until('!!'+q(editor),'the editor');await run(q(editor)+'.focus()');await win.webContents.insertText('unsaved ');await until('!!'+q('.file-edit-dirty'),'the unsaved mark');await run('document.activeElement.blur()');};
  const saved=()=>run('JSON.parse(localStorage.getItem("apex-deck.right-panel.v1"))');
  const dialog='[...document.querySelectorAll("[role=dialog],[role=alertdialog]")].find(d=>d.textContent.includes("Discard unsaved changes to notes.txt?"))';
  const asked=()=>run('!!'+dialog);
  const answer=async label=>{await until('!!'+dialog,'the question');await run('[...'+dialog+'.querySelectorAll("button")].find(b=>b.textContent==='+JSON.stringify(label)+').click()');await frame();};
  const press=async code=>{await run('(()=>{const mac=/Mac/.test(navigator.platform);window.dispatchEvent(new KeyboardEvent("keydown",{code:'+JSON.stringify(code)+',metaKey:mac,ctrlKey:!mac,shiftKey:true,bubbles:true,cancelable:true}))})()');await frame();};
  const tab=id=>'[data-tab-id='+id+'] [role=tab]';
  await edit();
`;

const scenario = (name, title, body) => test(title, { timeout: 120000 }, async () => {
  await withAppearanceApp(name, SETUP + body, { width: 1512, height: 945, plugins: [probe] });
});

scenario('unsaved-chat', 'unsaved edits survive a chat, and the hidden panel ignores keys', String.raw`
  await press('Backslash');
  await until(q('#thread-details')+'.classList.contains("full")','full screen');
  await click(tab('terminal'));
  await run('window.openChat({hostId:"local",room:"talk"})');
  await until('!!'+q('.talk-only-pane'),'the chat');
  assert.equal(await run('getComputedStyle('+q('#thread-details')+').display'),'none');
  assert.equal(await has('.details-backdrop'),false);
  assert.equal(await run('[...document.querySelectorAll(".right-panel-body")].every(b=>b.hidden)'),true,'every tab is told it is hidden');
  const before=await saved();
  await run('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true,cancelable:true}))');
  await press('Backquote');await press('Backslash');
  assert.deepEqual(await saved(),before);
  assert.equal(await asked(),false);
  await run('window.openChat(null)');
  await until('getComputedStyle('+q('#thread-details')+').display!=="none"','the panel again');
  await click(tab('files'));
  assert.match(await text(),/unsaved /);
`);

scenario('unsaved-shortcut', 'the terminal shortcut asks before it closes the panel', String.raw`
  await press('Backquote');
  assert.equal(await asked(),false,'switching to Terminal asks nothing');
  assert.equal((await saved()).active,'terminal');
  await press('Backquote');
  await answer('Cancel');
  assert.equal((await saved()).open,true);
  assert.match(await text(),/unsaved /);
  await press('Backquote');
  await answer('Discard');
  assert.equal((await saved()).open,false);
`);

scenario('unsaved-popout', 'popping out Files asks first, by menu and by drag', String.raw`
  const menu=async()=>{await run(q('[data-tab-id=files]')+'.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,clientX:900,clientY:60}))');await click('.right-panel-context [role=menuitem]');};
  const drag=async()=>{await run('(()=>{const el='+q('[data-tab-id=files]')+',r=el.getBoundingClientRect(),at=(x,y)=>({bubbles:true,button:0,pointerId:1,clientX:x,clientY:y});el.dispatchEvent(new PointerEvent("pointerdown",at(r.x+5,r.y+5)));window.dispatchEvent(new PointerEvent("pointermove",at(r.x+30,r.y+5)));window.dispatchEvent(new PointerEvent("pointerup",at(-200,-200)));})()');await frame();};
  const layoutBefore=await saved();
  for(const start of [menu,drag]){
    await start();
    await answer('Cancel');
    assert.deepEqual(await run('window.opened'),[]);
    assert.deepEqual(await saved(),layoutBefore);
    assert.match(await text(),/unsaved /);
  }
  await run('window.failOpen=true');
  await menu();await answer('Discard');
  assert.match(await text(),/unsaved /,'a window that fails to open keeps the edits');
  await run('window.failOpen=false');
  await menu();
  // The panel moves on while the question is up; Discard must not undo that.
  // A real click starts with a press, which also tells the strip the earlier drag is over.
  await run(q(tab('terminal'))+'.dispatchEvent(new PointerEvent("pointerdown",{bubbles:true,button:0,pointerId:1}));window.dispatchEvent(new PointerEvent("pointerup",{pointerId:1}))');
  await click(tab('terminal'));
  await answer('Discard');
  await until('!'+q('[data-tab-id=files]'),'Files to leave the panel');
  assert.deepEqual(await run('window.opened'),['files']);
  assert.equal(await run(q('[data-tab-id=terminal]')+'.classList.contains("active")'),true);
  await click('[aria-label="Sidebar options"]');
  await click('.right-panel-menu [aria-expanded]');
  await run('[...document.querySelectorAll(".right-panel-menu button.indent")].find(b=>b.textContent==="Files").click()');
  await click(file);
  await until('document.querySelector(".right-files-preview")?.textContent.includes("saved words")','the saved file');
  assert.equal(await has('.file-edit-dirty'),false);
  await click('[aria-label="Hide side panel"]');
  assert.equal(await asked(),false,'no leftover warning');
`);
