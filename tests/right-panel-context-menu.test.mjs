import test from 'node:test';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

// The real app, narrow enough that the side panel floats over the thread, in a Glass theme
// (whose backdrop-filter changes what a fixed menu inside the panel would be measured from).
const SCENARIO = String.raw`
  const session={version:1,workspaces:[{id:'w',name:'Sample',path:'/sample'}],panes:[{id:'a',workspaceId:'w',kind:'chat',title:'Thread',sample:true}],profiles:[],profileRevision:0,activeWorkspace:'w',focusedPane:'a',section:'threads',arrangements:{},canvasVersion:1};
  const layout={open:true,full:false,tabs:[{id:'details',kind:'details'},{id:'terminal',kind:'terminal'}],active:'details'};
  await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+');localStorage.setItem("apex-deck.right-panel.v1",'+JSON.stringify(JSON.stringify(layout))+')');
  await load();
  await run('window.apexDeck={popout:{open:async()=>({token:"t"}),close:async()=>{},update:async()=>{},onClosed:()=>()=>{},onAction:()=>()=>{}}};document.documentElement.dataset.deckTheme="glass"');
  await until('!!document.querySelector(".details-backdrop")','the floating side panel');
  await run('document.querySelector("[data-tab-id=terminal]").dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,clientX:innerWidth-2,clientY:innerHeight-2}))');
  await until('!!document.querySelector(".right-panel-context")','the tab menu');
  await frame();
  const box=await run('(()=>{const r=document.querySelector(".right-panel-context").getBoundingClientRect();return {left:r.left,top:r.top,right:r.right,bottom:r.bottom,w:innerWidth,h:innerHeight}})()');
  assert.ok(box.left>=0&&box.top>=0&&box.right<=box.w&&box.bottom<=box.h,'menu inside the window '+JSON.stringify(box));
  assert.equal(await run('document.activeElement.textContent'),'Open in new window');
  await run('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true,cancelable:true}))');
  await frame();
  assert.equal(await run('!!document.querySelector(".right-panel-context")'),false,'Escape closes the menu');
  assert.equal(await run('!!document.querySelector(".details-backdrop")'),true,'Escape leaves the side panel open');
  assert.equal(await run('document.activeElement.id'),'right-tab-terminal');
`;

test('the side-panel tab menu stays on screen, takes focus, and Escape closes only the menu', { timeout: 120000 }, async () => {
  await withAppearanceApp('tab-menu', SCENARIO, { width: 1000, height: 700 });
});
