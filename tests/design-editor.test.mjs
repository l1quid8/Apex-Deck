import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test(
  "Design recovers destroyed windows independently, adopts conflicting manifests, and retries interrupted saves",
  { timeout: 190000 },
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
      assert.match(out.output, /Destroyed windows recovered independently/);
      assert.match(out.output, /Quota recovery retained the latest edit and clear/);
      assert.match(out.output, /Undo coalescing preserved history, split different files, and cleaned round-trips/);

      const restart = path.join(temp, "restart");
      await fs.mkdir(restart);
      for (const phase of ["write", "read"]) {
        const processResult = await runElectronScenario(
          electron,
          path.resolve("tests/fixtures/design-editor-main.cjs"),
          restart,
          {
            attempts: 1,
            timeoutMs: 30000,
            env: { ...process.env, DESIGN_RESTART_PHASE: phase },
          },
        );
        assert.equal(processResult.code, 0, processResult.output);
        assert.match(
          processResult.output,
          phase === "write" ? /draft writer closed/ : /Fresh process recovered/,
        );
      }
    } finally {
      if (original === undefined) delete process.env.DESIGN_TEST_URL;
      else process.env.DESIGN_TEST_URL = original;
      await server.close();
      await fs.rm(temp, { recursive: true, force: true });
    }
  },
);
