import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('rain receives surface clicks after mounting in a hidden thread', { timeout: 90000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'landing-click-host-'));
  const html = `<div id="root" style="display:none"></div><script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {LandingTexture} from '/src/landing/LandingTexture.tsx';
    import {DEFAULT_LANDING_TEXTURE} from '/src/settings.ts';
    const h=React.createElement, root=createRoot(document.getElementById('root'));
    window.renderers=[]; window.unmount=()=>root.unmount();
    window.renderWithVisible=(visible)=>root.render(h('div',null,
      h('div',{className:'chat-body',style:{position:'relative',width:400,height:400}},
        h('div',{className:'empty',style:{marginLeft:100,paddingTop:100,width:100,height:100}},
          h(LandingTexture,{settings:DEFAULT_LANDING_TEXTURE,visible}),
          h('button',{id:'hero',onPointerDown:e=>e.stopPropagation()},'Add bots'))),
      h('div',{className:'agents-empty',style:{width:400,height:100}},h(LandingTexture,{settings:DEFAULT_LANDING_TEXTURE}))));
    window.renderWithVisible(true);
  </script>`;
  const server = await createServer({ logLevel:'error', server:{port:0}, plugins:[{
    name:'landing-pointer-fixture', enforce:'pre',
    load(id) {
      if (id.endsWith('/src/landing/renderer.ts')) return `
        export function createLandingRenderer(canvas) {
          const r={canvas,taps:[],resizes:[],visibilities:[],destroyed:false,
            resize(w,h){this.resizes.push([w,h])},
            setVisible(v){this.visibilities.push(v)},
            setSettings(){},pointerMove(){},
            pointerDown(x,y){this.taps.push({x,y})},pointerLeave(){},drawStatic(){},start(){},destroy(){this.destroyed=true}};
          window.renderers.push(r); return r;
        }`;
    },
    configureServer(s) { s.middlewares.use('/__landing_click',async(_req,res)=>{
      res.setHeader('Content-Type','text/html'); res.end(await s.transformIndexHtml('/__landing_click',html));
    }); },
  }] });
  await server.listen();
  const main = path.join(temp,'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron'), assert=require('node:assert/strict');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:800,height:700,webPreferences:{offscreen:true}});
      const run=code=>win.webContents.executeJavaScript(code);
      try {
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__landing_click');
        for(let i=0;i<200;i++){if(await run('window.renderers?.length===2'))break;await new Promise(r=>setTimeout(r,20));}
        assert.equal(await run('window.renderers.length'),2,'both hidden textures mounted');
        assert.equal(await run("document.querySelector('.landing-texture-wrap').offsetParent"),null,'fixture starts hidden');
        await run("document.getElementById('root').style.display='block'");
        await run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        await run("var body=document.querySelector('.chat-body');var rect=body.getBoundingClientRect();document.elementFromPoint(rect.left+20,rect.top+20).dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0,clientX:rect.left+20,clientY:rect.top+20}));");
        assert.deepEqual(await run('renderers[0].taps'),[{x:20,y:20}],'blank rain area must pulse after reveal');
        await run("document.getElementById('hero').dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0,clientX:rect.left+110,clientY:rect.top+110}))");
        assert.equal(await run('renderers[0].taps.length'),2,'capture survives stopped bubbling');
        await run("body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:2}))");
        assert.equal(await run('renderers[0].taps.length'),2,'right click does not pulse');
        await run("document.querySelector('.agents-empty').dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0}))");
        assert.equal(await run('renderers[1].taps.length'),1,'agents surface still responds');
        assert.equal(await run('renderers[0].taps.length'),2,'agents click stays out of thread');
        assert.deepEqual(await run('renderers[0].resizes[0]'),[0,0],'initial hidden resize reports 0x0');
        assert.ok(await run('renderers[0].resizes.some(([w,h])=>w>0&&h>0)'),'reveal reports positive dimensions');
        await run("document.getElementById('root').style.display='none'");
        await run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        assert.deepEqual(await run('renderers[0].resizes.at(-1)'),[0,0],'hiding again reports 0x0 to pause renderer');
        await run("document.getElementById('root').style.display='block'; window.renderWithVisible(false)");
        await run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        assert.equal(await run('renderers[0].visibilities.at(-1)'),false,'visible=false forwards to renderer.setVisible');
        await run('window.renderWithVisible(true)');
        await run('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        assert.equal(await run('renderers[0].visibilities.at(-1)'),true,'visible=true forwards to renderer.setVisible');
        await run("unmount();body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0}))");
        assert.equal(await run('renderers[0].taps.length'),2,'unmount removes listeners');
        assert.equal(await run('renderers.every(r=>r.destroyed)'),true);
        console.log('Hidden mount, reveal, capture, right click, agents isolation and cleanup passed'); app.exit(0);
      } catch(e) { console.error(e.stack); app.exit(1); }
    });
  `);
  try {
    const result = await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  } finally {
    await server.close(); fs.rmSync(temp,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});

test('same-origin preview iframe stays live across Settings focus transitions and cleans up on removal', { timeout: 90000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'landing-iframe-focus-'));
  const parentHtml = `<!doctype html><html><body>
    <button id="settings-ctl">Settings control</button>
    <div id="host"></div>
    <script>
      window.__topListeners = { focus: new Set(), blur: new Set() };
      const origAdd = window.addEventListener.bind(window);
      const origRem = window.removeEventListener.bind(window);
      window.addEventListener = function(type, listener, options) {
        if (type === 'focus' || type === 'blur') window.__topListeners[type].add(listener);
        return origAdd(type, listener, options);
      };
      window.removeEventListener = function(type, listener, options) {
        if (type === 'focus' || type === 'blur') window.__topListeners[type].delete(listener);
        return origRem(type, listener, options);
      };
      window.__mountIframe = () => {
        const iframe = document.createElement('iframe');
        iframe.id = 'preview-frame';
        iframe.sandbox = 'allow-scripts allow-same-origin';
        iframe.style.cssText = 'width:400px;height:300px;border:0;display:block;';
        iframe.src = '/__landing_iframe_child';
        document.getElementById('host').appendChild(iframe);
      };
    </script>
  </body></html>`;
  const childHtml = `<!doctype html><html><body style="margin:0">
    <div class="chat-body" style="position:relative;width:400px;height:300px">
      <div class="empty" style="position:relative;width:400px;height:300px">
        <div id="root"></div>
        <button id="preview-ctl">Preview button</button>
      </div>
    </div>
    <script>
      window.__drawCalls = 0;
      const origGetContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function(kind, opts) {
        if (kind !== 'webgl2') return origGetContext.call(this, kind, opts);
        return {
          VERTEX_SHADER: 0x8b31, FRAGMENT_SHADER: 0x8b30, COMPILE_STATUS: 0x8b81, LINK_STATUS: 0x8b82,
          TEXTURE_2D: 0x0de1, RGBA: 0x1908, RGBA8: 0x8058, UNSIGNED_BYTE: 0x1401, UNPACK_FLIP_Y_WEBGL: 0x9240,
          TEXTURE_MIN_FILTER: 0x2801, TEXTURE_MAG_FILTER: 0x2800, TEXTURE_WRAP_S: 0x2802, TEXTURE_WRAP_T: 0x2803,
          LINEAR: 0x2601, NEAREST: 0x2600, CLAMP_TO_EDGE: 0x812f, FRAMEBUFFER: 0x8d40, COLOR_ATTACHMENT0: 0x8ce0,
          TRIANGLES: 0x0004, COLOR_BUFFER_BIT: 0x4000, BLEND: 0x0be2, SRC_ALPHA: 0x0302, ONE_MINUS_SRC_ALPHA: 0x0303,
          TEXTURE0: 0x84c0, TEXTURE1: 0x84c1,
          createShader: () => ({}), shaderSource() {}, compileShader() {}, getShaderParameter: () => true,
          getShaderInfoLog: () => '', deleteShader() {}, createProgram: () => ({}), attachShader() {},
          linkProgram() {}, getProgramParameter: () => true, getProgramInfoLog: () => '', deleteProgram() {},
          createTexture: () => ({}), deleteTexture() {}, bindTexture() {}, pixelStorei() {}, texImage2D() {},
          texParameteri() {}, createFramebuffer: () => ({}), deleteFramebuffer() {}, bindFramebuffer() {},
          framebufferTexture2D() {}, createVertexArray: () => ({}), deleteVertexArray() {}, bindVertexArray() {},
          getExtension: () => null, getUniformLocation: () => ({}), viewport() {}, useProgram() {},
          uniform1f() {}, uniform2f() {}, uniform3f() {}, uniform1i() {}, uniform1iv() {}, uniform4fv() {},
          activeTexture() {}, clearColor() {}, clear() {}, enable() {}, blendFunc() {},
          drawArrays() { window.__drawCalls += 1; },
        };
      };
    </script>
    <script type="module">
      import React from 'react';
      import { createRoot } from 'react-dom/client';
      import { LandingTexture } from '/src/landing/LandingTexture.tsx';
      import { DEFAULT_LANDING_TEXTURE } from '/src/settings.ts';
      const root = createRoot(document.getElementById('root'));
      root.render(React.createElement(LandingTexture, { settings: DEFAULT_LANDING_TEXTURE }));
      window.__childReady = true;
    </script>
  </body></html>`;
  const server = await createServer({ logLevel: 'error', server: { port: 0 }, plugins: [{
    name: 'landing-iframe-fixture',
    configureServer(s) {
      s.middlewares.use('/__landing_iframe_parent', (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(parentHtml);
      });
      s.middlewares.use('/__landing_iframe_child', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await s.transformIndexHtml('/__landing_iframe_child', childHtml));
      });
    },
  }] });
  await server.listen();
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const { app, BrowserWindow } = require('electron'), assert = require('node:assert/strict');
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    app.whenReady().then(async () => {
      const win = new BrowserWindow({ show: false, width: 800, height: 600, webPreferences: { offscreen: true } });
      const run = (code) => win.webContents.executeJavaScript(code);
      try {
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__landing_iframe_parent');
        win.focusOnWebView();
        await run("document.getElementById('settings-ctl').focus(); window.__mountIframe();");
        for (let i = 0; i < 200; i++) {
          if (await run("document.getElementById('preview-frame')?.contentWindow?.__childReady === true")) break;
          await sleep(25);
        }
        assert.equal(await run("document.getElementById('preview-frame').contentWindow.__childReady"), true, 'iframe mounted');
        assert.equal(await run("window.__topListeners.focus.size"), 1, 'parent has one focus listener');
        assert.equal(await run("window.__topListeners.blur.size"), 1, 'parent has one blur listener');

        // 1. Focus stays in parent Settings control (iframe document itself is unfocused): preview must animate.
        await run("document.getElementById('settings-ctl').focus()");
        assert.equal(await run("document.hasFocus()"), true, 'parent document is focused');
        assert.equal(await run("document.getElementById('preview-frame').contentDocument.hasFocus()"), false, 'iframe document is not focused');
        const beforeParentFocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        await sleep(180);
        const afterParentFocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.ok(afterParentFocus > beforeParentFocus, 'preview keeps drawing while Settings control holds focus');

        // 2. Focus moves into iframe, then back to parent Settings control: preview keeps animating.
        await run("document.getElementById('preview-frame').contentDocument.getElementById('preview-ctl').focus()");
        assert.equal(await run("document.getElementById('preview-frame').contentDocument.hasFocus()"), true, 'iframe gained focus');
        const beforeIframeFocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        await sleep(180);
        const afterIframeFocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.ok(afterIframeFocus > beforeIframeFocus, 'preview draws while iframe holds focus');

        await run("document.getElementById('settings-ctl').focus()");
        assert.equal(await run("document.hasFocus()"), true, 'parent still focused after clicking back to Settings');
        assert.equal(await run("document.getElementById('preview-frame').contentDocument.hasFocus()"), false, 'iframe lost focus when clicking Settings');
        const beforeBackToSettings = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        await sleep(180);
        const afterBackToSettings = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.ok(afterBackToSettings > beforeBackToSettings, 'preview does not freeze when clicking back into Settings');

        // 3. Blurring the whole window pauses draws; refocusing resumes them.
        win.blurWebView();
        await sleep(80);
        assert.equal(await run("document.hasFocus()"), false, 'parent document blurred');
        const duringBlurStart = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        await sleep(180);
        const duringBlurEnd = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.equal(duringBlurEnd, duringBlurStart, 'preview pauses when top window loses focus');

        win.focusOnWebView();
        await sleep(180);
        const afterRefocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.ok(afterRefocus > duringBlurEnd, 'preview resumes when top window regains focus');

        // 4. Blurring the whole window while focus is inside the iframe also pauses draws.
        await run("document.getElementById('preview-frame').contentDocument.getElementById('preview-ctl').focus()");
        win.blurWebView();
        await sleep(80);
        const duringIframeBlurStart = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        await sleep(180);
        const duringIframeBlurEnd = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.equal(duringIframeBlurEnd, duringIframeBlurStart, 'preview pauses when OS window blurs from iframe focus');

        win.focusOnWebView();
        await sleep(180);
        const afterIframeRefocus = await run("document.getElementById('preview-frame').contentWindow.__drawCalls");
        assert.ok(afterIframeRefocus > duringIframeBlurEnd, 'preview resumes after refocusing from iframe blur');

        // 5. Removing the iframe element without React unmount cleans up parent-window focus/blur listeners.
        await run("document.getElementById('preview-frame').remove()");
        assert.equal(await run("window.__topListeners.focus.size"), 0, 'removing iframe detaches parent focus listener');
        assert.equal(await run("window.__topListeners.blur.size"), 0, 'removing iframe detaches parent blur listener');

        console.log('Iframe focus transitions and removal cleanup passed');
        app.exit(0);
      } catch (e) { console.error(e.stack); app.exit(1); }
    });
  `);
  try {
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close(); fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
