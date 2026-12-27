import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { register } from "node:module";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

register(new URL("./helpers/tsx-loader.mjs", import.meta.url), { parentURL: import.meta.url });
const React = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { MessageActions } = await import("../src/phone/MessageActions.tsx");
const { SelectionActions } = await import("../src/SelectionActions.tsx");
const { SUB_THREAD_FROM_REPLY, ONE_LEVEL_MAX } = await import("../src/subThreads.ts");
const noop = () => {};

const now = new Date(2026, 9, 22, 10).getTime();
const actions = ({ mine = false, at = now, ...extra } = {}) => renderToStaticMarkup(React.createElement(MessageActions, {
  message: { seq: 1, speaker: mine ? { kind: "human" } : { kind: "bot", id: "null" }, text: "A message.", at },
  now, who: "Null", shown: "A message.", expanded: false, copied: false, onToggle: noop, onCopy: noop, onQuote: noop,
  pinned: false, pinning: false, onPin: noop, busy: false, onGoBack: noop, onFork: noop, asking: false, ...extra,
}));
const button = (html) => html.match(/<button[^>]*msg-action sub-thread[^>]*>/)?.[0];

test("a bot's reply shows Start sub-thread after Copy, without expanding", () => {
  const html = actions({ onSubThread: noop });
  const primary = html.slice(html.indexOf("message-primary-actions"), html.indexOf("message-action-items"));
  assert.ok(primary.indexOf("msg-action copy") < primary.indexOf("msg-action sub-thread"), "in the always-visible row, after Copy");
  assert.match(button(html), new RegExp(`aria-label="${SUB_THREAD_FROM_REPLY}"`));
  assert.match(button(html), new RegExp(`title="${SUB_THREAD_FROM_REPLY}"`));
  assert.doesNotMatch(button(html), /disabled/);
});

test("your own message never has it, and neither does a thread without sub-threads", () => {
  assert.equal(button(actions({ mine: true, onSubThread: noop })), undefined);
  assert.equal(button(actions()), undefined);
});

test("when blocked it stays visible, off, and says why", () => {
  const tag = button(actions({ onSubThread: noop, subThreadBlocked: ONE_LEVEL_MAX }));
  assert.match(tag, /disabled=""/);
  assert.match(tag, new RegExp(`title="${ONE_LEVEL_MAX}"`));
  assert.ok(tag.includes(`aria-label="${SUB_THREAD_FROM_REPLY} (${ONE_LEVEL_MAX})"`));
});

test("the picked-text bubble and the reply row fit on one line on narrow phones", { timeout: 150000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "phone-sub-thread-"));
  const rows = [];
  for (const at of [new Date(2026, 9, 21, 12, 59), new Date(2026, 8, 30, 12, 59), new Date(2025, 11, 30, 12, 59)])
    for (const expanded of [false, true]) for (const copied of [false, true])
      rows.push(`<div class="ph-said"><div class="ph-msg">A message.</div>${actions({ at: at.getTime(), expanded, copied, onSubThread: noop })}</div>`);
  const bubble = renderToStaticMarkup(React.createElement(SelectionActions, { x: 0, y: 300, side: "above", canExplain: true, onAdd: noop, onExplain: noop, onSubThread: noop }));
  const html = `<html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head><body style="margin:0"><div class="ph-app"><div class="phone-frame"><div class="ph-content ph-chat">${rows.join("")}</div>${bubble}</div></div><script type="module">import '/src/styles.css'; import '/src/glass-theme.css'; import '/src/clay-theme.css'; import '/src/phone/phone.css'; import '/src/phone/phone-themes.css'; window.ready = true;</script></body></html>`;
  const server = await createServer({
    cacheDir: path.join(temp, "vite-cache"), server: { port: 0 }, logLevel: "error",
    plugins: [{ name: "phone-sub-thread", configureServer(server) {
      server.middlewares.use("/__phone-sub-thread", async (_req, res) => {
        res.setHeader("Content-Type", "text/html");
        res.end(await server.transformIndexHtml("/__phone-sub-thread", html));
      });
    } }],
  });
  // The bubble is placed at the frame's middle, as for text picked there.
  const measure = `(()=>{
    const frame=document.querySelector('.phone-frame').getBoundingClientRect();
    const bubble=document.querySelector('.selection-actions'); bubble.style.left=frame.width/2+'px';
    const box=(el)=>{const r=el.getBoundingClientRect();return {left:r.left-frame.left,right:r.right-frame.left,width:r.width,height:r.height,mid:(r.top+r.bottom)/2,clipped:el.scrollWidth>el.clientWidth+1,cls:el.className};};
    return {frame:frame.width,bubble:box(bubble),buttons:[...bubble.children].map(box),
      rows:[...document.querySelectorAll('.ph-said')].map(row=>[...row.querySelectorAll('.msg-action,.message-time')].filter(el=>el.getClientRects().length).map(box))};
  })()`;
  try {
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__phone-sub-thread`;
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron');
      const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{
        const win=new BrowserWindow({show:false,width:440,height:1000,webPreferences:{contextIsolation:true,sandbox:true}});
        const run=code=>win.webContents.executeJavaScript(code);
        try{
          await win.loadURL(${JSON.stringify(url)});
          for(let i=0;i<200 && !await run('!!window.ready');i++) await new Promise(r=>setTimeout(r,20));
          assert.equal(await run('!!window.ready'),true,'fixture renders');
          for(const width of [320,340,341,348,349,355,356,357,360,361,375,376,390,400,401,402,440]){
            win.setContentSize(width,1000);
            await run('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const s=await run(${JSON.stringify(measure)});
            console.log(width+'px bubble '+s.bubble.width.toFixed(1)+' x '+s.bubble.height+', widest row ends at '+Math.max(...s.rows.flat().map(i=>i.right)).toFixed(1));
            const oneLine=(items)=>Math.max(...items.map(i=>i.mid))-Math.min(...items.map(i=>i.mid))<1;
            const where=width+'px '+JSON.stringify(s.bubble);
            {
              assert.equal(s.buttons.length,3);
              assert.ok(oneLine(s.buttons),'bubble on one line: '+where);
              assert.ok(s.bubble.width<=s.frame-16+.5,'bubble keeps the 8px margins: '+where);
              for(const b of s.buttons){assert.ok(b.height>=36,'36px tap: '+where);assert.equal(b.clipped,false,where);}
            }
            for(const items of s.rows){
              const seen=width+'px '+JSON.stringify(items);
              assert.ok(oneLine(items),'reply row on one line: '+seen);
              for(const item of items){
                assert.ok(item.left>=-.5 && item.right<=s.frame+.5,'item fits phone: '+seen);
                assert.equal(item.clipped,false,'readable: '+seen);
                if(item.cls.includes('msg-action')) assert.ok(item.height>=36 && item.width>=(width>340?32:28),'tap target: '+seen);
              }
            }
          }
          app.exit(0);
        }catch(error){console.error(error.stack);app.exit(1);}
      });
    `);
    const result = await runElectronScenario(electron, main, temp);
    console.log(result.output);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
