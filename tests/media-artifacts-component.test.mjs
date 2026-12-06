import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

// Pin to Artifacts in a real Chromium: the shared player in a stand-in
// transcript (tests/fixtures/media-artifacts-app.tsx), the real ArtifactsPanel
// and the real phone sheet. Set MEDIA_SHOTS=<folder> to keep screenshots.
test("Pin puts media in Artifacts, where it keeps playing; a missing file shows Try again; Remove keeps the file", { timeout: 150000 }, async () => {
  const root = fileURLToPath(new URL("../", import.meta.url));
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), "deck-media-pins-"));
  const shots = process.env.MEDIA_SHOTS ? path.resolve(process.env.MEDIA_SHOTS) : "";
  const vite = await createServer({ root, configFile: false, cacheDir: path.join(temp, "vite"), server: { middlewareMode: true, hmr: false, watch: null }, logLevel: "error", esbuild: { jsx: "automatic" } });
  const server = http.createServer((req, res) => {
    if (!req.url.startsWith("/fixture")) return vite.middlewares(req, res);
    res.setHeader("content-type", "text/html");
    res.end('<!doctype html><html data-theme="dark"><body style="margin:0"><div id="root"></div><script type="module" src="/tests/fixtures/media-artifacts-app.tsx"></script></body></html>');
  });
  try {
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    const base = `http://127.0.0.1:${server.address().port}/fixture`;
    const main = path.join(temp, "main.cjs");
    await fs.writeFile(main, `
      const { app, BrowserWindow } = require("electron");
      const assert = require("node:assert/strict");
      const fs = require("node:fs");
      const path = require("node:path");
      const shots = ${JSON.stringify(shots)};
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 1180, height: 760, webPreferences: { offscreen: true, autoplayPolicy: "no-user-gesture-required" } });
        const run = (code) => win.webContents.executeJavaScript(code);
        const wait = async (code) => { for (let i = 0; i < 400; i++) { if (await run(code)) return; await new Promise((r) => setTimeout(r, 25)); } throw Error("Timed out: " + code); };
        const pause = (ms) => new Promise((r) => setTimeout(r, ms));
        const shot = async (name) => { if (!shots) return; await pause(150); const image = await win.webContents.capturePage(); fs.mkdirSync(shots, { recursive: true }); fs.writeFileSync(path.join(shots, name), image.toPNG()); };
        const click = (scope, text) => run("[...document.querySelectorAll(" + JSON.stringify(scope) + ")].find((b) => b.textContent.trim() === " + JSON.stringify(text) + ").click()");
        try {
          // Desktop.
          await win.loadURL(${JSON.stringify(base)});
          await wait("document.querySelector('.fixture-reply .media-audio audio')?.readyState >= 1");
          await wait("document.querySelector('.fixture-reply .media-image img')?.complete");
          await click(".fixture-reply .media-audio .media-action", "Pin");
          await wait("document.querySelector('.artifacts-media .media-audio audio')?.readyState >= 1");
          const saved = JSON.parse(await run("JSON.stringify(t.file)"));
          assert.deepEqual(saved.artifacts.map((a) => a.kind), ["audio", "audio"]);
          assert.deepEqual(saved.artifacts[1].versions[0].media, { kind: "audio", path: "/work/out/theme.wav", by: "forge" });
          assert.ok(JSON.stringify(saved).length < 1000, "only a reference is saved");
          assert.equal(await run("[...document.querySelectorAll('.artifacts-media .media-action')].some((b) => b.textContent === 'Pin')"), false, "a pinned player has no second Pin");
          console.log("pin saves a reference and opens it");

          await click(".fixture-reply .media-audio .media-action", "Pin");
          assert.equal(await run("t.saves.length"), 1, "pinning again writes nothing");
          assert.equal(await run("t.file.artifacts.length"), 2, "pinning again does not duplicate");
          console.log("pinning twice opens the existing pin");

          await run("t.el = document.querySelector('.artifacts-media audio'); t.el.muted = true; t.el.play()");
          await wait("t.el.currentTime > 0.3 && !t.el.paused");
          const before = await run("t.el.currentTime");
          const reads = await run("t.reads.length");
          await run("{ const box = document.querySelector('.fixture-transcript'); box.scrollTop = box.scrollHeight }");
          for (let i = 0; i < 3; i++) { await run("t.addMessage()"); await pause(150); }
          await run("document.querySelector('.fixture-transcript').scrollTop = 0");
          await pause(300);
          assert.equal(await run("document.querySelector('.artifacts-media audio') === t.el"), true, "the same player, not a new one");
          assert.equal(await run("t.el.paused"), false, "still playing");
          assert.ok(await run("t.el.currentTime") > before, "and moving");
          assert.equal(await run("t.reads.length"), reads, "the file is not read again");
          console.log("pinned audio keeps playing while the thread scrolls and new messages arrive");
          await run("document.querySelector('.fixture-transcript').scrollTop = 120");
          await shot("desktop-pinned-audio-playing.png");

          await run("t.inline = document.querySelector('.fixture-reply .media-audio audio'); t.inline.muted = true; t.inline.play()");
          await wait("!t.inline.paused && t.el.paused");
          await run("t.inline.pause()");
          console.log("starting another player pauses the pin");

          await click(".fixture-reply .media-image .media-action", "Pin");
          await wait("document.querySelector('.artifacts-media .media-image img')?.complete");
          await shot("desktop-pinned-picture.png");

          await run("document.querySelector('.artifacts-title').click()");
          await wait("document.querySelectorAll('.artifacts-list button').length === 3");
          await shot("desktop-artifacts-list.png");
          await run("[...document.querySelectorAll('.artifacts-list button')].find((b) => b.textContent.includes('old-take.wav')).click()");
          await wait("document.querySelector('.artifacts-media .media-missing')");
          const missingReads = await run("t.reads.filter((p) => p.includes('old-take')).length");
          await click(".artifacts-media .media-action", "Try again");
          await wait("t.reads.filter((p) => p.includes('old-take')).length === " + (missingReads + 1));
          await wait("document.querySelector('.artifacts-media .media-missing')");
          await shot("desktop-pin-file-gone.png");
          console.log("a pin whose file is gone shows Try again");

          await run("document.querySelector('[aria-label=\\"Remove from Artifacts\\"]').click()");
          await wait("t.file.artifacts.length === 2 && !t.file.artifacts.some((a) => a.id === 'gone')");
          assert.equal(await run("t.deletes"), 0);
          await wait("document.querySelectorAll('.artifacts-list button').length === 2");
          console.log("remove takes the entry out, and nothing else");

          // Phone.
          win.setSize(390, 844);
          await win.loadURL(${JSON.stringify(base + "?phone&open=song")});
          await wait("document.querySelector('.ph-art-media audio')?.readyState >= 1");
          await run("t.el = document.querySelector('.ph-art-media audio'); t.el.muted = true; t.el.play()");
          await wait("t.el.currentTime > 0.3 && !t.el.paused");
          assert.equal(await run("t.imports.includes('forge:/work/out/theme.wav')"), true, "read through the reply's agent");
          await shot("phone-pinned-audio.png");
          await run("t.closeSheet()");
          await pause(200);
          assert.equal(await run("t.el.isConnected"), false);
          assert.equal(await run("t.el.paused"), true, "closing the sheet stops playback");
          console.log("phone: the pin plays, and closing the sheet stops it");

          await win.loadURL(${JSON.stringify(base + "?phone")});
          await wait("document.querySelectorAll('.ph-art-row').length === 3");
          await shot("phone-artifacts-list.png");
          await run("[...document.querySelectorAll('.ph-art-row')].find((b) => b.textContent.includes('old-take')).click()");
          await wait("document.querySelector('.ph-art-media .media-missing')");
          await shot("phone-pin-file-gone.png");
          await click(".ph-art-one button", "Remove from Artifacts");
          await wait("document.querySelectorAll('.ph-art-row').length === 2");
          assert.equal(await run("t.disk().artifacts.some((a) => a.id === 'gone')"), false);
          console.log("phone: a missing file shows Try again, and Remove saves");
          app.exit(0);
        } catch (error) { console.error(error.stack); app.exit(1); }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 120000 });
    assert.equal(result.code, 0, result.output);
    for (const line of ["pin saves a reference", "pinning twice opens", "keeps playing while the thread scrolls", "starting another player pauses the pin", "file is gone shows Try again", "remove takes the entry out", "closing the sheet stops it", "Remove saves"]) {
      assert.match(result.output, new RegExp(line), result.output);
    }
  } finally {
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
    await vite.close();
    await fs.rm(temp, { recursive: true, force: true });
  }
});
