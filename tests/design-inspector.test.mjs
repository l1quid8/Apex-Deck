import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test(
  "Design selection keeps the Inspector closed, the Inspector overlays the canvas, and Play works under Hand",
  { timeout: 120000 },
  async () => {
    const temp = await fs.mkdtemp(path.join(os.tmpdir(), "deck-inspector-"));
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
        path.resolve("tests/fixtures/design-inspector-main.cjs"),
        temp,
        { timeoutMs: 90000 },
      );
      assert.equal(out.code, 0, out.output);
      assert.match(out.output, /Inspector is-sheet at 460px kept/);
      assert.match(out.output, /Inspector is-side at 720px kept/);
      assert.match(out.output, /Play received clicks with Hand active/);
      // The grip drag, remembered size and keyboard nudge all report; a run that
      // exits early with no output must not pass as green.
      assert.match(out.output, /is-sheet grip resized \d+ -> \d+px at 460px/);
      assert.match(out.output, /is-side grip resized \d+ -> \d+px at 720px/);
      assert.match(out.output, /Rapid colour opacity drag coalesced into one Cmd\+Z undo step/);
    } finally {
      if (original === undefined) delete process.env.DESIGN_TEST_URL;
      else process.env.DESIGN_TEST_URL = original;
      await server.close();
      await fs.rm(temp, { recursive: true, force: true });
    }
  },
);
