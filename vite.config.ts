import { defineConfig } from "vite";
import { checkedChannel, nightlyIdentity } from "./desktop/channelIdentity.mjs";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const { version } = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8"));

// The same commit and dirty flag apex-daemon's build.rs records, so the app
// can tell when a service was built from something else.
function git(args: string[]): string | null {
  try { return execFileSync("git", args, { cwd: fileURLToPath(new URL(".", import.meta.url)), encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim(); }
  catch { return null; }
}
// A packaging run pins the commit once (scripts/package-pinned.mjs) so this
// bundle and the service binary carry the same stamp; only ask git when
// nothing pinned us.
const pinned = (process.env.APEX_BUILD_COMMIT ?? "").trim();
const commit = pinned || git(["rev-parse", "--short=12", "HEAD"]) || "unknown";
const dirty = process.env.APEX_BUILD_DIRTY !== undefined
  ? process.env.APEX_BUILD_DIRTY === "true"
  : commit !== "unknown" && !!git(["status", "--porcelain", "--untracked-files=no"]);
const build = { commit, dirty };

// DIAGNOSTIC (temporary): APEX_VITE_TRACE=1 makes each dev server say which
// address it listens on and name any request still unanswered after 5 s, for
// the Windows Electron test hangs.
const viteTrace = process.env.APEX_VITE_TRACE ? [{
  name: "apex-vite-trace",
  configureServer(server: import("vite").ViteDevServer) {
    const t0 = Date.now();
    const pending = new Map<number, { url: string; at: number }>();
    let next = 0;
    const say = (text: string) => process.stdout.write(`[vite-trace +${((Date.now() - t0) / 1000).toFixed(1)}s] ${text}\n`);
    server.httpServer?.once("listening", () => say(`listening on ${JSON.stringify(server.httpServer?.address())}`));
    const info = server.config.logger.info;
    server.config.logger.info = (msg, opts) => { if (/optimiz|reload/i.test(msg)) say(msg); info(msg, opts); };
    server.middlewares.use((req, res, nextMiddleware) => {
      const id = ++next;
      pending.set(id, { url: req.url ?? "", at: Date.now() });
      res.on("close", () => pending.delete(id));
      nextMiddleware();
    });
    const timer = setInterval(() => {
      for (const p of pending.values()) if (Date.now() - p.at > 5000) say(`unanswered ${Math.round((Date.now() - p.at) / 1000)}s: ${p.url}`);
    }, 10000);
    timer.unref();
    server.httpServer?.once("close", () => clearInterval(timer));
  },
}] : [];

export default defineConfig({
  plugins: [react(), ...viteTrace, {
    name: "release-channel",
    generateBundle() {
      const channel = checkedChannel(process.env.APEX_CHANNEL ?? "stable");
      const stamp = { channel };
      if (channel === "nightly") {
        const full = git(["rev-parse", "--verify", "HEAD"]);
        if (!full || !full.startsWith(commit)) throw new Error("Nightly build revision mismatch");
        if (!/^[1-9]\d*$/.test(process.env.APEX_BUILD_NUMBER ?? "")) throw new Error("APEX_BUILD_NUMBER must be a positive decimal integer");
        Object.assign(stamp, nightlyIdentity({ commit: full, buildNumber: Number(process.env.APEX_BUILD_NUMBER) }));
      }
      this.emitFile({ type: "asset", fileName: "channel.json", source: JSON.stringify(stamp) });
    },
  }],
  // Shown in Settings › General.
  define: { __APP_VERSION__: JSON.stringify(version), __APP_BUILD__: JSON.stringify(build) },
  clearScreen: false,
  server: { host: "127.0.0.1", allowedHosts: [".ts.net", "localhost"], ws: { host: "127.0.0.1" }, watch: { ignored: ["**/target/**"] } },
  build: {
    rolldownOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        phone: fileURLToPath(new URL("./phone.html", import.meta.url)),
      },
      // Large libraries get their own long-lived chunks, shared by the desktop
      // and phone entries, instead of one oversized shared chunk.
      output: {
        codeSplitting: {
          groups: [
            { name: "react", test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/ },
            { name: "xterm", test: /node_modules[\\/]@xterm[\\/]/ },
          ],
        },
      },
    },
  },
});
