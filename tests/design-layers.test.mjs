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

test(
  "nested layer selection, original sandbox interactions and source-backed editing",
  { timeout: 90000 },
  async () => {
    const root = fileURLToPath(new URL("../", import.meta.url));
    const temp = await fs.mkdtemp(path.join(os.tmpdir(), "deck-layers-"));
    const vite = await createServer({
      root,
      configFile: false,
      cacheDir: path.join(temp, "vite"),
      server: { middlewareMode: true, hmr: false, watch: null },
      logLevel: "error",
      esbuild: { jsx: "automatic" },
    });
    const server = http.createServer((req, res) => {
      if (req.url !== "/fixture") return vite.middlewares(req, res);
      res.setHeader("content-type", "text/html");
      res.end(
        '<style>body{margin:0}.design-board-frame{display:block;border:0;transform-origin:0 0}aside{width:260px}</style><div id="root"></div><script type="module" src="/tests/fixtures/design-layers-app.tsx"></script>',
      );
    });
    try {
      await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
      const fixture = await fs.readFile(path.join(root, "tests/fixtures/design-layers-main.cjs"), "utf8");
      const main = path.join(temp, "main.cjs");
      await fs.writeFile(
        main,
        fixture.replace(
          "process.argv[2]",
          JSON.stringify("http://127.0.0.1:" + server.address().port + "/fixture"),
        ),
      );
      const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 75000 });
      assert.equal(result.code, 0, result.output);
      // The fixture reports each check; an early exit with no output must not
      // pass as a green run.
      assert.match(result.output, /unparseable colour falls back to plain text field/, result.output);
      assert.match(result.output, /theme colour writes to the artboard root/, result.output);
      assert.match(result.output, /background-image upload embeds data URL with preview and compact summary/, result.output);
      assert.match(result.output, /img Image source upload writes data URL src/, result.output);
      assert.match(result.output, /Theme image upload writes url\(data:\.\.\.\) to artboard root/, result.output);
    } finally {
      server.closeAllConnections();
      await new Promise((resolve) => server.close(resolve));
      await vite.close();
      await fs.rm(temp, { recursive: true, force: true });
    }
  },
);
