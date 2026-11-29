import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test(
  "Pinch and Cmd+scroll zoom the Design canvas around the pointer",
  { timeout: 120000 },
  async () => {
    const temp = await fs.mkdtemp(path.join(os.tmpdir(), "deck-wheel-zoom-"));
    const page = "/__inspector";
    const server = await createServer({
      cacheDir: path.join(temp, "cache"),
      server: { port: 0, hmr: false },
      logLevel: "error",
      plugins: [
        {
          name: "design-inspector-fixture",
          configureServer(vite) {
            vite.middlewares.use(page, async (_req, res) => {
              res.setHeader("content-type", "text/html");
              res.end(
                await vite.transformIndexHtml(
                  page,
                  '<style>body{margin:0}</style><div id="root"></div><script type="module" src="/tests/fixtures/design-editor-app.tsx"></script>',
                ),
              );
            });
          },
        },
      ],
    });
    const original = process.env.DESIGN_TEST_URL;
    try {
      await server.listen();
      process.env.DESIGN_TEST_URL =
        "http://127.0.0.1:" + server.httpServer.address().port + page;
      const out = await runElectronScenario(
        electron,
        path.resolve("tests/fixtures/design-wheel-zoom-main.cjs"),
        temp,
        { timeoutMs: 90000 },
      );
      assert.equal(out.code, 0, out.output);
      assert.match(out.output, /Pinch over artboard zoomed .* around the pointer/);
      assert.match(out.output, /Cmd\+wheel on canvas zoomed out/);
      assert.match(out.output, /Prototype round trip kept zoom and artboard position/);
      assert.match(out.output, /Relay forwards only zoom coordinates and rejects off-board points/);
      assert.match(out.output, /Plain scroll left zoom alone/);
    } finally {
      if (original === undefined) delete process.env.DESIGN_TEST_URL;
      else process.env.DESIGN_TEST_URL = original;
      await server.close();
      await fs.rm(temp, { recursive: true, force: true });
    }
  },
);
