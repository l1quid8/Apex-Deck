import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { execFileSync } from "node:child_process";
import electron from "electron";
import { build } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

// Mount the real composer with synthetic, deliberately delayed room lookups.
// The closed fixture has no bridge, no live account and no network origin.
test("active composer identity follows the mounted draft across equivalent rooms", { timeout:120000 }, async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),"deck-composer-routing-"));
  try {
    const html = path.join(dir,"check.html");
    await build({
      configFile:false,envFile:false,publicDir:false,logLevel:"error",
      define:{ "process.env.NODE_ENV":JSON.stringify("production"), __APP_VERSION__:JSON.stringify("test"), __APP_BUILD__:JSON.stringify("test") },
      build:{ outDir:dir,emptyOutDir:false,minify:false,lib:{
        entry:path.resolve("tests/fixtures/composer-routing.mjs"),name:"ComposerCheck",
        formats:["iife"],fileName:() => "fixture.js",cssFileName:"fixture",
      } },
    });
    // Vite emits the component styles separately. Without them the
    // landing canvas grows its observed parent on every backing resize.
    const styles = fs.readFileSync(path.join(dir,"fixture.css"),"utf8");
    assert.match(styles,/\.landing-texture-wrap\b/);
    assert.doesNotMatch(styles,/<\/style/i);
    fs.writeFileSync(path.join(dir,"error.js"),`
      const fail = reason => document.body.dataset.outcome ??= String(reason).slice(0,100);
      window.addEventListener("error",e=>fail(e.message));
      window.addEventListener("unhandledrejection",e=>fail(e.reason));`);
    fs.writeFileSync(html,`<!doctype html><meta charset="utf-8">
      <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src data:">
      <style>${styles}</style>
      <body><main></main><aside></aside><script src="./error.js"></script><script src="./fixture.js"></script></body>`);
    if (process.env.COMPOSER_HEADLESS_SHELL) {
      const output = execFileSync(process.env.COMPOSER_HEADLESS_SHELL,
        ["--disable-background-networking","--no-first-run","--host-resolver-rules=MAP * ~NOTFOUND",
          "--user-data-dir="+path.join(dir,"browser"),"--dump-dom","--virtual-time-budget=13000",pathToFileURL(html).href],
        { encoding:"utf8",timeout:30000,maxBuffer:2**22,stdio:["ignore","pipe","pipe"] });
      assert.equal(output.match(/<body[^>]*data-outcome="([^"]+)"/)?.[1],"passed");
      return;
    }
    const main = path.join(dir,"start.cjs");
    fs.writeFileSync(main,`
      const {app,BrowserWindow}=require("electron");
      app.whenReady().then(async () => {
        const win = new BrowserWindow({show:false,webPreferences:{backgroundThrottling:false}});
        await win.loadFile(${JSON.stringify(html)});
        for (let i=0;i<300;i++) {
          const outcome=await win.webContents.executeJavaScript("document.body.dataset.outcome");
          if (outcome) { console.log(outcome); app.exit(outcome==="passed"?0:1); return; }
          await new Promise(resolve => setTimeout(resolve,50));
        }
        app.exit(2);
      }).catch(()=>app.exit(3));`);
    const result = await runElectronScenario(electron,main,dir,{ attempts:1 });
    assert.equal(result.code,0,result.output.slice(-500));
  } finally {
    fs.rmSync(dir,{recursive:true,force:true});
  }
});
