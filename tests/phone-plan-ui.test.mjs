import test from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build } from "vite";
import electron from "electron";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test("iPhone actions require a reviewed local request, preserve waiting input and prevent duplicate saves", { timeout: 60000 }, async () => {
  const temp = mkdtempSync(join(tmpdir(), "alfred-phone-plan-"));
  try {
    mkdirSync(join(temp, "web"));
    const web = join(temp, "web");
    const script = join(temp, "main.cjs");
    const entry = join(process.cwd(), "phone-plan-fixture.tsx");
    const contents = `
          import React from "react";
          import { createRoot } from "react-dom/client";
          import "./src/styles.css";
          import "./src/phone/phone.css";
          import { PhoneActions } from "./src/phone/PhoneActions.tsx";
          window.requests = [];
          window.review = args => new Promise(resolve => {
            window.requests.push(args);
            window.respond = resolve;
          });
          const messages = [
            { id: "m1", kind: "chat", role: "assistant", text: "Review estimate\\nPrivate detail" },
            { id: "m2", kind: "chat", role: "human", text: "Plan trip" }
          ];
          const root = createRoot(document.getElementById("root"));
          window.renderActions = (owner, ids) => root.render(<PhoneActions owner={owner}
            messages={messages.filter(item => ids.includes(item.id))} close={() => window.done = true}/>);
          window.renderActions("mac", []);
        `;
    await build({
      configFile: false, logLevel: "error",
      define: { "process.env.NODE_ENV": JSON.stringify("production") },
      plugins: [{
        name: "synthetic-iphone", enforce: "pre",
        resolveId(id) {
          if (id === entry) return entry;
          if (id === "@capacitor/core") return "fixture-native";
        },
        load(id) {
          if (id === entry) return contents;
          if (id === "fixture-native") return `
              export const Capacitor = { getPlatform: () => "ios", isPluginAvailable: () => true };
              export const registerPlugin = name => ({
                capabilities: async () => ({alarm: location.hash === "#alarms"}),
                review: args => window.review(args)
              });
            `;
        },
      }],
      build: { outDir: web, emptyOutDir: false, lib: { entry, name: "PhonePlanFixture", formats: ["iife"], fileName: () => "app.js", cssFileName: "app" } },
    });
    writeFileSync(join(web,"index.html"), '<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="app.css"><div id="root" class="ph-app"></div><script src="app.js"></script>');
    writeFileSync(script, `
      const { app, BrowserWindow } = require("electron");
      const assert = require("node:assert/strict");
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 320, height: 680, webPreferences: { backgroundThrottling: false } });
        const run = code => win.webContents.executeJavaScript(code);
        const wait = async code => {
          for (let i=0; i<100; i++) {
            if (await run(code)) return;
            await new Promise(r=>setTimeout(r,20));
          }
          throw Error(code+" "+await run('JSON.stringify([document.body.innerText,window.requests?.length,document.hidden])'));
        };
        try {
          await win.loadFile(${JSON.stringify(join(web,"index.html"))});
          await wait('!!document.querySelector("input")');
          await run(\`
            Object.defineProperty(document,"hidden",{value:false});
            window.submit=document.querySelector(".ph-local-plan button.primary");
            window.choice=document.querySelector("select");
            window.kindButtons=document.querySelectorAll("[role=group] button");
            window.statusText=()=>document.querySelector("[role=status]")?.textContent;
            true;
          \`);
          assert.equal(await run('document.body.scrollWidth <= innerWidth'), true);
          assert.equal(await run('submit.disabled && kindButtons[2].disabled'), true);
          assert.equal(await run('requests.length'),0);
          assert.equal(await run('choice'), null);
          await run('renderActions("mac", ["m1","m2"])');
          await wait('!!document.querySelector("select")');
          await run('window.choice=document.querySelector("select"); choice.value="m1"; choice.dispatchEvent(new Event("change",{bubbles:true}))');
          await wait('!submit.disabled');
          await run('renderActions("mac", ["m2"])');
          await wait('submit.disabled && document.querySelector("input").value === ""');
          await run('choice.value="m2";choice.dispatchEvent(new Event("change",{bubbles:true}))');
          await wait('!submit.disabled');
          await run('renderActions("vps", ["m1","m2"])');
          await wait('submit.disabled && document.querySelector("input").value === ""');
          assert.equal(await run('requests.length'),0);
          await run('choice.value="m1";choice.dispatchEvent(new Event("change",{bubbles:true}));kindButtons[1].click()');
          await wait('!submit.disabled');
          await run('submit.click();submit.click()');
          await wait('requests.length === 1');
          const [saved] = await run('requests');
          assert.deepEqual(Object.keys(saved).sort(),['kind','timestamp','title','utcOffsetMinutes']);
          assert.equal(saved.title,"Review estimate");
          assert.equal(saved.kind,"reminder");
          assert.ok(saved.timestamp>Date.now());
          await run('respond({state:"waiting"})');
          await wait('statusText()?.includes("Unlock")');
          assert.equal(await run('submit.textContent'),"Resume review");
          assert.equal(await run('document.querySelector("input").value'),saved.title);
          await run('submit.click()');
          await wait('requests.length === 2');
          await run('respond({state:"denied"})');
          await wait('statusText()?.includes("iPhone Settings")');
          assert.match(await run('getComputedStyle(submit).backgroundImage'), /linear-gradient/);
          await run('submit.click()');
          await wait('requests.length === 3');
          await run('respond({ok:true})');
          await wait('statusText()?.includes("verify")');
          await run('document.querySelector(".ph-local-plan button.primary").click()');
          assert.equal(await run('window.done && requests.length === 3'),true);
          await win.loadFile(${JSON.stringify(join(web,"index.html"))},{hash:"alarms",query:{second:"1"}});
          await run('renderActions("mac", ["m1","m2"])');
          await wait('!!document.querySelector("select") && document.querySelectorAll("[role=group] button")[2]?.disabled === false');
          await run(\`
            Object.defineProperty(document,"hidden",{value:false});
            document.querySelectorAll("[role=group] button")[2].click();
            const choice=document.querySelector("select");
            choice.value="m2";
            choice.dispatchEvent(new Event("change",{bubbles:true}));
          \`);
          await wait('!document.querySelector(".ph-local-plan button.primary").disabled');
          await run('document.querySelector(".ph-local-plan button.primary").click()');
          await wait('requests[0]?.kind === "alarm"');
          await run('respond({state:"saved"})');
          await wait('document.querySelector("[role=status]")?.textContent.includes("Alarm scheduled")');
          app.exit(0);
        } catch (error) { console.error(error.stack); app.exit(1); }
      });
    `);
    const result = await runElectronScenario(electron, script, temp, { timeoutMs: 20000, attempts: 1 });
    assert.equal(result.code,0,result.output);
  } finally {
    rmSync(temp,{recursive:true,force:true});
  }
});
