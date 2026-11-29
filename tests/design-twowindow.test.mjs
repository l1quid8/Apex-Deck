import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import electron from "electron";
import { createServer, normalizePath } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const html = '<div id="root"></div><script>window.__errs=[];addEventListener("error",function(e){window.__errs.push(String(e.message))});addEventListener("unhandledrejection",function(e){window.__errs.push("REJ "+String(e.reason&&e.reason.stack||e.reason))});</script><script type="module" src="/src/main.tsx"></script>';

test("two windows: the tool picker closes detached Design, and detached Artifacts selects Phone and chat selects Home in the sidebar", { timeout: 260000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "deck-design-twowindow-"));
  let server;
  const httpServer = http.createServer();
  try {
    server = await createServer({
      configFile: false,
      define: { __APP_BUILD__: JSON.stringify("test"), __APP_VERSION__: JSON.stringify("test") },
      root,
      cacheDir: path.join(temp, "vite"),
      server: { middlewareMode: true, hmr: false, ws: { server: httpServer }, watch: null, fs: { strict: false } },
      logLevel: "error",
      plugins: [{
        name: "design-twowindow-fixture",
        enforce: "pre",
        resolveId(source, importer) {
          if (/\/src\/(backend\.ts|PopoutApp\.tsx)$/.test(normalizePath(importer ?? "")) && /^\.\/electronShell(?:\.ts)?$/.test(source)) {
            return path.join(here, "fixtures/design-twowindow-app.tsx");
          }
        },
        transform(code, id) {
          if (normalizePath(id) === normalizePath(path.join(root, "src/backend.ts"))) return code + "\nexport { demoBackend };";
        },
        configureServer(vite) {
          vite.middlewares.use(async (req, res, next) => {
            const pathname = (req.url || "").split("?")[0];
            if (pathname !== "/__design_twowindow") return next();
            res.setHeader("content-type", "text/html");
            res.end(await vite.transformIndexHtml(pathname, html));
          });
        },
      }],
    });
    httpServer.on("request", server.middlewares);
    await new Promise((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
    const port = httpServer.address().port;
    const page = "http://127.0.0.1:" + port + "/__design_twowindow";

    const preload = path.join(root, "desktop/preload.cjs");
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, fs.readFileSync(path.join(here, "fixtures", "design-twowindow-main.cjs"), "utf8").replace("__PAGE__", page).replace('"__PRELOAD__"', () => JSON.stringify(preload)));

    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 220000 });
    assert.equal(result.code, 0, result.output);

    const line = result.output.split("\n").filter((l) => l.trim().startsWith("{")).pop();
    assert.ok(line, "no result line: " + result.output);
    const out = JSON.parse(line);

    assert.equal(out.homeWindowClosed, true, "the detached Home window closed");
    assert.equal(out.afterTool.title, "Home", "Home is selected in the sidebar");

    assert.equal(out.afterArtifacts.title, "Phone", "Phone from detached Artifacts");
    assert.equal(out.afterChat.title, "Home", "Home from the detached chat badge, reversing Phone");

    for (const stage of [out.afterTool, out.afterArtifacts, out.afterChat]) {
      assert.equal(stage.activeDesign, "true");
      assert.equal(stage.draft, "half-written note");
      assert.equal(stage.tldr, "true");
      assert.deepEqual(stage.attachments, ["/test/design-worktree/attachments/note.txt"]);
      assert.equal(stage.designs, 1);
    }
  } finally {
    if (server) await server.close();
    if (httpServer.listening) await new Promise((resolve) => httpServer.close(resolve));
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
