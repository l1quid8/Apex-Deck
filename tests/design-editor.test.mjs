import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test(
  "Design edits survive conflicts, room switches, reopen and an interrupted board creation",
  { timeout: 130000 },
  async () => {
    const temp = await fs.mkdtemp(path.join(os.tmpdir(), "deck-editor-"));
    const page = "/__editor";
    const original = process.env.DESIGN_TEST_URL;
    const server = await createServer({
      cacheDir: path.join(temp, "cache"),
      server: { port: 0, hmr: false },
      logLevel: "error",
      plugins: [
        {
          name: "design-editor-fixture",
          configureServer(vite) {
            vite.middlewares.use(page, async (_req, res) => {
              res.setHeader("content-type", "text/html");
              res.end(
                await vite.transformIndexHtml(
                  page,
                  '<div id="root"></div><script type="module" src="/tests/fixtures/design-editor-app.tsx"></script>',
                ),
              );
            });
          },
        },
      ],
    });
    try {
      await server.listen();
      process.env.DESIGN_TEST_URL =
        "http://127.0.0.1:" + server.httpServer.address().port + page;
      const out = await runElectronScenario(
        electron,
        path.resolve("tests/fixtures/design-editor-main.cjs"),
        temp,
        { timeoutMs: 60000 },
      );
      assert.equal(out.code, 0, out.output);
      assert.match(out.output, /pinned design passed/);
    } finally {
      if (original === undefined) delete process.env.DESIGN_TEST_URL;
      else process.env.DESIGN_TEST_URL = original;
      await server.close();
      await fs.rm(temp, { recursive: true, force: true });
    }
  },
);
