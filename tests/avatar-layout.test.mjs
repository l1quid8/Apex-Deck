import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// Measure the real component with the size overrides used in both renderers.
// Checking the shell alone misses a collapsed grid or a clipped photo preview.
const html = `<!doctype html><body><main style="display:flex;align-items:center;gap:16px;padding:24px">
  <div class="ph-by" data-size="sm"></div>
  <div class="ph-chat-stack" data-size="sm"></div>
  <div class="ph-tabs" data-size="sm"></div>
  <div class="queued-inline"><span class="q-for" data-size="sm"></span></div>
  <div class="composer-bots" data-chip-style="tiles" data-size="sm"></div>
  <div class="assistant-float-avatar" data-size="sm"></div>
  <div class="al-identity-photo" data-size="lg"></div>
  <div class="ph-app" style="display:contents"><div class="al-identity-photo" data-size="lg"></div></div>
  <div class="al-photo-preview" data-size="lg"></div>
  <div data-size="lg"></div>
  <div id="meter"></div>
</main><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { flushSync } from 'react-dom';
  import { Avatar } from '/src/Avatar.tsx';
  import { AssistantWorkspaceAvatar } from '/src/AssistantWorkspaceAvatar.tsx';
  import { VoiceCallBar } from '/src/voice/VoiceCallControls.tsx';
  import { useAssistantVoice } from '/src/voice/useAssistantVoice.ts';
  import { voiceController } from '/src/voice/coordinator.ts';
  import { PhoneCallBar } from '/src/phone/VoiceCall.tsx';
  import '/src/styles.css';
  import '/src/assistant-float.css';
  import '/src/bot-chip-styles.css';
  import '/src/alfred/parts/Identity.css';
  import '/src/alfred/parts/Photo.css';
  import '/src/phone/phone.css';
  const face = { seed: 'wiseup', color: '#2dd4bf' };
  for (const host of document.querySelectorAll('[data-size]')) {
    const avatar = createRoot(host);
    // Working, so there are cells to measure. avatar-still.test.mjs holds the still drawing to them.
    flushSync(() => avatar.render(React.createElement(Avatar, { ...face, size: host.dataset.size, working: true })));
  }
  const meter = document.getElementById('meter');
  const root = createRoot(meter);
  window.draw = (context, plan) => {
    window.IS_REACT_ACT_ENVIRONMENT = true;
    try {
      React.act(() => root.render(React.createElement(Avatar, {
        ...face, working: true, levels: {context: 0.05, plan: 0.8}, refills: {context, plan},
      })));
    } finally {
      delete window.IS_REACT_ACT_ENVIRONMENT;
    }
  };
  window.draw(0, 0);
  // Flush each effect and compare nodes in one renderer turn. Waiting for
  // frames and Electron round trips can outlast the refill on a busy runner.
  window.checkRefills = () => {
    const cells = () => [...meter.querySelectorAll('i')];
    const lit = cells().map(p => p.classList.contains('on'));
    window.draw(1, 0);
    const first = cells();
    const pixels = first.map((p, i) => ({
      lit: lit[i], refill: p.classList.contains('refill'), delay: p.style.animationDelay,
    }));
    window.draw(2, 0);
    const repeated = cells();
    window.draw(2, 1);
    const switched = cells();
    return pixels.map((pixel, i) => ({
      ...pixel, restarted: first[i] !== repeated[i], planRestarted: repeated[i] !== switched[i],
    }));
  };
  const until = async test => {
    for (let i=0; i<120; i++) {
      if (test()) return;
      await new Promise(resolve => requestAnimationFrame(resolve));
    }
    throw Error('Timed out waiting for ' + test);
  };
  window.checkPhotos = async () => {
    const host = document.createElement('div');
    document.body.append(host);
    const root = createRoot(host);
    const requests = [];
    const avatarApi = { asset(input) { return new Promise(resolve => requests.push({input, resolve})); } };
    const image = {assetId:'owl', sha256:'hash', mime:'image/png', width:64, height:64};
    const assistant = {hostId:'mac', assistantId:'alfred'};
    const draftImage = {owner:{kind:'creation',hostId:'mac',draftId:'draft'},generationId:'preview'};
    const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const png = document.createElement('canvas');
    png.width = png.height = 64;
    const data = await new Promise(resolve => png.toBlob(resolve));
    const states = [];
    for (const owner of [{assistant}, {draftImage}]) {
      const render = n => flushSync(() => root.render(React.createElement(Avatar, {
        ...face, ...owner, image, avatarApi, working:true, scramble:n,
        levels:{context:0, plan:0}, refills:{context:n, plan:n},
      })));
      render(1);
      const loadingCells = host.querySelectorAll('i').length;
      const request = requests.shift();
      request.resolve(data);
      await until(() => host.querySelector('img'));
      const img = host.querySelector('img');
      await img.decode();
      render(2);
      await frame();
      const icon = host.firstElementChild;
      states.push({
        loadingCells, owner: request.input.assistantId ?? request.input.generationId,
        width: img.naturalWidth, fit: getComputedStyle(img).objectFit, same: img === host.querySelector('img'),
        grid: getComputedStyle(icon).gridTemplateColumns, effects: host.querySelectorAll('i, .battery, .working, .identicon-low').length,
        animations: host.getAnimations({subtree:true}).length,
      });
    }
    // A decoder failure shows Deck's stable fallback. Clearing the picture
    // explicitly should restore the same seed and bring back the shimmer.
    flushSync(() => root.render(React.createElement(Avatar, { ...face, assistant, image, avatarApi, working:true })));
    requests.shift().resolve(new Blob(['bad png'], {type:'image/png'}));
    await until(() => host.querySelector('.identicon-still'));
    const fallback = host.querySelector('.identicon').innerHTML;
    flushSync(() => root.render(React.createElement(Avatar, face)));
    const restored = host.querySelector('.identicon').innerHTML === fallback;
    flushSync(() => root.render(React.createElement(Avatar, {...face, working:true})));
    const pixels = host.querySelectorAll('.working i').length;
    root.unmount();
    host.remove();
    return {states, restored, pixels};
  };
  window.checkCalls = async () => {
    const host = document.createElement('div');
    document.body.append(host);
    const root = createRoot(host);
    const scope = {hostId:'mac', roomId:'assistant:a', participantId:'a'};
    const state = {status:'listening', scope, muted:false};
    window.apexDeck = {voice:{}};
    voiceController.getState = () => state;
    const voice = {controller:voiceController, subscribe:()=>()=>{}, candidates:()=>[], view:()=>({})};
    const image = {assetId:'owl',sha256:'hash',mime:'image/png',width:300,height:150};
    const lane = {name:'A', assistant:{hostId:'mac', id:'a', look:{...face,kind:'image',image}},
      sendRequest:async()=>{}, cancelReply:async()=>{}};
    const backend = {
      supports:cap=>cap==='assistant_avatar_generation_v1',
      call:async(cmd,input)=>{
        if (cmd!=='personal_avatar_asset'||input.assistantId!=='a'||input.assetId!=='owl') throw Error(cmd);
        return {base64:document.createElement('canvas').toDataURL().split(',')[1]};
      },
    };
    let otherHost;
    function Calls() {
      const props = useAssistantVoice({lane, backend, settings:{look:'bar'}});
      otherHost = !!props.who('a', {...scope, hostId:'other'}).avatar;
      const who = () => ({...face, avatar:React.createElement(AssistantWorkspaceAvatar, {lane, backend})});
      return React.createElement(React.Fragment, null,
        React.createElement(VoiceCallBar, props), React.createElement(PhoneCallBar, {voice, who}));
    }
    flushSync(() => root.render(React.createElement(Calls)));
    await until(() => host.querySelector('.voice-callbar img')?.naturalWidth && host.querySelector('.ph-call-bar img')?.naturalWidth);
    const grids = host.querySelectorAll('.identicon-pattern').length;
    root.unmount();
    host.remove();
    return {grids, otherHost};
  };
</script></body>`;

function measure() {
  return [...document.querySelectorAll('.identicon')].map(icon => {
    const box = icon.getBoundingClientRect();
    const radius = parseFloat(getComputedStyle(icon).borderTopLeftRadius);
    const corner = radius * (1 - Math.SQRT1_2);
    const pixels = [...icon.querySelectorAll('i')].map(i => i.getBoundingClientRect());
    return {
      host: icon.parentElement.className || icon.className,
      count: pixels.length,
      cols: new Set(pixels.map(p => p.left)).size,
      rows: new Set(pixels.map(p => p.top)).size,
      inside: pixels.every(p => p.width >= 1 && p.height >= 1 && p.left >= box.left + corner &&
        p.right <= box.right - corner && p.top >= box.top + corner && p.bottom <= box.bottom - corner),
    };
  });
}

test('Deck patterns fit ten rows and columns, while custom photos stay intact in chat and calls', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'avatar-layout-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'avatar-layout', configureServer(vite) {
      vite.middlewares.use('/__avatars', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await vite.transformIndexHtml('/__avatars', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const {app, BrowserWindow} = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({show:false, width:800, height:240, webPreferences:{backgroundThrottling:false}});
        // Electron preserves rejected promise errors but masks synchronous exceptions.
        const run = code => win.webContents.executeJavaScript('(async () => (' + code + '))()');
        const frame = () => run('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__avatars');
        await frame();
        const results = await run(${JSON.stringify('(' + measure + ')()')});
        assert.equal(results.length, 11);
        for (const r of results) assert.deepEqual([r.count,r.cols,r.rows,r.inside], [100,10,10,true], JSON.stringify(r));
        assert.equal(await run('document.querySelector(".identicon-low").textContent'), 'low');
        assert.equal(await run('document.querySelectorAll(".refill").length'), 0);
        assert.equal(await run('getComputedStyle(document.querySelector("#meter i.on")).animationName'), 'identicon-shimmer');
        const pixels = await run('checkRefills()');
        assert.equal(pixels.length, 100);
        for (const [i, {lit, refill, delay, restarted, planRestarted}] of pixels.entries()) {
          const shouldRefill = lit && i % 10 < 6;
          assert.equal(refill, shouldRefill, 'cell ' + i);
          if (shouldRefill) assert.equal(delay, (9 - Math.floor(i/10)) * 62 + 'ms');
          assert.equal(restarted, shouldRefill, 'repeat context at cell ' + i);
          // The plan refill restarts the two shared columns and leaves context alone.
          assert.equal(planRestarted, lit && i % 10 >= 4, 'start plan at cell ' + i);
        }
        const photos = await run('checkPhotos()');
        assert.equal(photos.pixels, 100);
        assert.equal(photos.restored, true);
        for (const [index, owner] of ['alfred', 'preview'].entries()) {
          assert.deepEqual(photos.states[index], {owner, loadingCells:0, width:64, fit:'cover', same:true, grid:'none', effects:0, animations:0});
        }
        win.webContents.debugger.attach();
        await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
        await run('draw(3,2)');
        await frame();
        assert.equal(await run('document.querySelector("#meter").getAnimations({subtree:true}).length'), 0);
        assert.equal(await run('document.querySelectorAll(".refill").length'), 0);
        // Nothing moves, so a working picture is the still drawing, not 100 cells.
        assert.equal(await run('document.querySelectorAll("#meter i").length'), 0);
        assert.equal(await run('document.querySelectorAll("#meter .identicon-still").length'), 1);
        assert.deepEqual(await run('checkCalls()'),{grids:0, otherHost:false});
        app.exit(0);
      }).catch(error => { console.error(error); app.exit(1); });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
