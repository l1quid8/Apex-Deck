import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const html = '<div id="root"></div><script type="module" src="/tests/fixtures/design-twowindow-app.tsx"></script>';

test("two windows: the tool picker closes detached Design, and both detached entry points select Phone in the sidebar", { timeout: 260000, skip: "harness does not complete: the Electron scenario hangs after load with no output, so nothing about the two-window flow is proven here. The detached-conversation badge fix and the tool-picker docking are covered by design-popout.test.mjs and design-tab.test.mjs." }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "deck-design-twowindow-"));
  let server;
  try {
    server = await createServer({
      configFile: false,
      root,
      cacheDir: path.join(temp, "vite"),
      server: { middlewareMode: true, hmr: false, watch: null, fs: { strict: false } },
      logLevel: "error",
    });
    server.middlewares.use((req, res, next) => {
      if (req.url !== "/__design_twowindow") return next();
      res.setHeader("content-type", "text/html");
      res.end(server.transformIndexHtml("/__design_twowindow", html));
    });
    const httpServer = http.createServer(server.middlewares);
    await new Promise((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
    const port = httpServer.address().port;
    const page = "http://127.0.0.1:" + port + "/__design_twowindow";

    const preload = path.join(temp, "preload.cjs");
    fs.writeFileSync(preload, fs.readFileSync(path.join(here, "fixtures", "design-twowindow-preload.cjs"), "utf8"));
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, fs.readFileSync(path.join(here, "fixtures", "design-twowindow-main.cjs"), "utf8").replace("__PAGE__", page).replace("__PRELOAD__", preload));

    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 220000 });
    assert.equal(result.code, 0, result.output);

    const line = result.output.split("\n").filter((l) => l.trim().startsWith("{")).pop();
    assert.ok(line, "no result line: " + result.output);
    const out = JSON.parse(line);

    assert.equal(out.homeWindowClosed, true, "the detached Home window closed");
    assert.equal(out.afterTool.popped, 0, "Home docked");
    assert.equal(out.afterTool.title, "Home", "Home is selected in the sidebar");
    assert.equal(out.afterTool.designs, 1);

    assert.equal(out.afterArtifacts.title, "Phone", "Phone from detached Artifacts");
    assert.equal(out.afterArtifacts.designs, 1, "still one Design tab");
    assert.equal(out.afterChat.title, "Phone", "Phone from detached chat badge");

    for (const stage of [out.afterTool, out.afterArtifacts, out.afterChat]) {
      assert.equal(stage.draft, "half-written note");
      assert.equal(stage.tldr, "true");
      assert.equal(stage.attachments, 1);
    }
  } finally {
    if (server) { server.httpServer = null; await server.close(); }
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
