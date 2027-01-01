import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { createServer } from 'vite';
import { PROTOCOL } from '../../src/generated/protocol.ts';
import { runElectronScenario } from './electron-test.mjs';

const electronBinary = createRequire(import.meta.url)('electron');
const MACHINE = 'ws://phone-test.invalid';

/** Runs in the page, before the app: the phone's one machine, answering the daemon's own protocol from memory. */
function machineInPage(address, welcome, saved, extra) {
  const host = window.host = { ...saved, calls: [], unknown: [], seq: 0, hear() {} };
  host.emit = (event, payload) => host.hear({ seq: ++host.seq, event, payload });
  host.say = (id, speaker, text) => {
    const { transcript } = host.rooms[id];
    const message = { seq: transcript.length, speaker, text, at: Date.now() };
    transcript.push(message);
    host.emit('room-event', { room: id, event: { type: 'message_added', message } });
  };
  const post = (call, id, text) => { host.calls.push(call); host.say(id, { kind: 'human' }, text); };
  const commands = {
    hello: () => ({ ...welcome, last_seq: host.seq }),
    session_load: () => host.session, session_save: ({ session }) => { host.session = session; }, settings_load: () => ({}), post_capabilities: () => ({ keep_default_v1: true }),
    room_state: ({ id }) => ({ snapshot: host.rooms[id], active: [], approvals: [], questions: [], plan: false }),
    room_steps: () => null, room_refresh_plans: () => null, room_targets: ({ id }) => host.rooms[id].participants.slice(0, 1).map((who) => who.id),
    room_post: ({ id, text }) => post(['post', text], id, text),
    room_post_to: ({ id, text, targets }) => post(['post', text, targets], id, text),
    ...extra(host),
  };
  const answer = (line) => {
    const { id, cmd, args } = JSON.parse(line);
    setTimeout(async () => {
      if (!commands[cmd]) host.unknown.push(cmd);
      try { const reply = commands[cmd](args ?? {}); host.hear({ id, ok: (reply instanceof Promise ? await reply : reply) ?? null }); } catch (error) { host.hear({ id, err: String(error) }); }
    });
  };
  if (saved.paired) {
    // Paired by QR code: the same lines, through the native plugin instead of a socket.
    let hear, handle = 0;
    const native = {
      connect: () => {
        const mine = ++handle;
        host.hear = (frame) => hear({ type: 'line', handle: mine, line: JSON.stringify(frame) });
        setTimeout(() => hear({ type: 'opened', handle: mine }));
        return { handle: mine };
      },
      send: ({ line }) => answer(line),
    };
    window.Capacitor = {
      PluginHeaders: [{ name: 'ApexRemote', methods: [...['identity', 'setMode', 'connect', 'send', 'close'].map((name) => ({ name, rtype: 'promise' })), { name: 'addListener', rtype: 'callback' }] }],
      nativePromise: async (_plugin, method, options) => native[method]?.(options) ?? { endpointId: 'phone' },
      nativeCallback: (_plugin, _method, _options, callback) => { hear = callback; return 'listener'; },
    };
  }
  const Real = window.WebSocket;
  // Vite's own socket still goes through.
  window.WebSocket = Object.assign(function (url, protocols) {
    if (!String(url).startsWith(address)) return new Real(url, protocols);
    const socket = Object.assign(new EventTarget(), { close() {}, send: answer });
    host.hear = (frame) => socket.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(frame) }));
    host.drop = () => socket.dispatchEvent(new Event('close'));
    setTimeout(() => socket.dispatchEvent(new Event('open')));
    return socket;
  }, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
}

/**
 * Run `scenario` (source text for the body of an async function) against the real phone app in
 * Electron, paired with one machine. `machine` is what that machine holds: `session`, `rooms` by id
 * and `capabilities`, with a `hostId` if it owns an assistant and `paired` if the phone scanned its QR code;
 * `commands(host)` answers daemon commands of the test's own,
 * at once or with a promise.
 * Inside the scenario: win, run(code), until(code), sleep(ms), shot(name), box, open(title),
 * type(text), send(), press(scope, label), calls() for what the machine was asked, and assert.
 */
export async function withPhoneApp(name, machine, commands, scenario, { width = 393, height = 852, timeoutMs = 70000 } = {}) {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), `${name}-`));
  const server = await createServer({
    cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error',
    plugins: [{ name: 'phone-machine', transformIndexHtml: (_html, { server: { config } }) => {
      const app = JSON.parse(config.define.__APP_BUILD__);
      const welcome = { ...(machine.paired ? { access: { tier: 'full' } } : {}), protocol: PROTOCOL, host_id: machine.hostId ?? 'local', boot_id: 'test', resumed: false, version: JSON.parse(config.define.__APP_VERSION__), build_commit: app.commit, build_dirty: app.dirty, capabilities: machine.capabilities ?? [] };
      const args = [MACHINE, welcome, machine].map((value) => JSON.stringify(value).replaceAll('<', '\\u003c'));
      return [{ tag: 'script', injectTo: 'head-prepend', children: `(${machineInPage})(${args}, ${commands})` }];
    } }],
  });
  await server.listen();
  const url = `http://localhost:${server.httpServer.address().port}/`;
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');
    const assert=require('node:assert/strict');
    const fs=require('node:fs');
    const SHOTS=${JSON.stringify(process.env.APPEARANCE_SHOTS ?? '')};
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:${width},height:${height},useContentSize:true,enableLargerThanScreen:true,webPreferences:{contextIsolation:true,sandbox:true,backgroundThrottling:false,offscreen:true}});
      win.setContentSize(${width},${height});
      win.webContents.on('console-message',(e)=>{ if(e.level==='error'||e.level===3) console.log('[page]',e.message); });
      const run=async code=>{ try { return await win.webContents.executeJavaScript(code); } catch(error) { throw new Error(String(error)+" in renderer script: "+code); } };
      const sleep=ms=>new Promise(r=>setTimeout(r,ms));
      const until=async(code,what)=>{ for(let i=0;i<500;i++){ if(await run(code)) return; await sleep(20);} assert.fail('timed out: '+(what||code)+'\\n'+await run('document.body.innerText.slice(0,2000)')); };
      const shot=async(file)=>{ if(!SHOTS) return; await sleep(300); fs.writeFileSync(SHOTS+'/'+file+'.png',(await win.webContents.capturePage()).toPNG()); };
      const box='document.querySelector(".ph-composer textarea")';
      const button=(scope,label)=>'[...document.querySelectorAll('+JSON.stringify(scope+' button')+')].find(b=>!b.disabled&&b.textContent.trim()==='+JSON.stringify(label)+')';
      const press=async(scope,label)=>{ await until('!!'+button(scope,label),label); await run(button(scope,label)+'.click()'); };
      const type=async(text)=>{ await run('(()=>{const b='+box+';b.focus();Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(b,'+JSON.stringify(text)+');b.dispatchEvent(new Event("input",{bubbles:true}));})()'); await until(box+'.value==='+JSON.stringify(text)); };
      const send=async()=>{ await until('!!document.querySelector(".ph-send:not(:disabled)")','Send'); await run('document.querySelector(".ph-send").click()'); await until(box+'.value===""','the message to go'); };
      const open=async(title)=>{ const row='[...document.querySelectorAll("button")].find(b=>b.textContent.includes('+JSON.stringify(title)+'))'; await until('!!'+row,title); await run(row+'.click()'); await until('!!'+box,'the thread to open'); };
      const calls=()=>run('window.host.calls.splice(0)');
      try {
        await win.loadURL(${JSON.stringify(url)}+'branding/mark.svg');
        await run('localStorage.setItem("apex-deck.phone.machines.v1",'+${JSON.stringify(JSON.stringify(JSON.stringify([{ id: 'local', name: 'Studio', kind: 'mac', ...(machine.paired ? { transport: 'iroh', hostEndpointId: 'ab'.repeat(32), addrs: [], pairedAt: 1 } : { url: MACHINE, token: 'test' }) }])))}+')');
        await win.loadURL(${JSON.stringify(url)}+'phone.html');
        await (async()=>{ ${scenario} })();
        app.exit(0);
      } catch(error){ console.error(error); app.exit(1); }
    });
  `);
  try {
    const { code, output } = await runElectronScenario(electronBinary, main, temp, { timeoutMs });
    assert.equal(code, 0, output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
}
