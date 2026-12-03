import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  buildDevServerUrl,
  createPhoneHmrViteConfig,
  ensureLoopbackCert,
  normalizeAllowedHost,
  parseArgs,
  parsePort,
  resolveSourceRepo,
  resolveTailscaleHost,
  rewritePhoneRootUrl,
} from "../scripts/iphone-dev-hmr.mjs";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

test("normalizeAllowedHost accepts Tailscale MagicDNS and localhost only", () => {
  assert.equal(normalizeAllowedHost("MacBook-Pro.tail47d5c7.ts.net."), "macbook-pro.tail47d5c7.ts.net");
  assert.equal(normalizeAllowedHost("localhost"), "localhost");
  assert.equal(normalizeAllowedHost("127.0.0.1"), "127.0.0.1");

  for (const bad of ["", ".ts.net", "ts.net", "example.com", "mac.ts.net.evil.com", "https://mac.ts.net", "mac.ts.net/foo", "user@mac.ts.net"]) {
    assert.throws(() => normalizeAllowedHost(bad), `expected ${bad} to be rejected`);
  }
});

test("resolveTailscaleHost reads Self.DNSName from tailscale status JSON", () => {
  const host = resolveTailscaleHost({
    execFile: () => JSON.stringify({ Self: { DNSName: "macbook-pro.tail47d5c7.ts.net." } }),
  });
  assert.equal(host, "macbook-pro.tail47d5c7.ts.net");

  assert.equal(
    resolveTailscaleHost({
      explicitHost: "dev-box.tail1234.ts.net",
      execFile: () => { throw new Error("should not shell out when explicitHost is set"); },
    }),
    "dev-box.tail1234.ts.net",
  );
});

test("buildDevServerUrl enforces HTTPS on Tailscale and validates ports", () => {
  assert.equal(
    buildDevServerUrl({ host: "macbook-pro.tail47d5c7.ts.net", tsPort: 8443 }),
    "https://macbook-pro.tail47d5c7.ts.net:8443",
  );
  assert.equal(
    buildDevServerUrl({ host: "macbook-pro.tail47d5c7.ts.net", tsPort: 443 }),
    "https://macbook-pro.tail47d5c7.ts.net",
  );
  assert.equal(
    buildDevServerUrl({ host: "127.0.0.1", tsPort: 5190, protocol: "http" }),
    "http://127.0.0.1:5190",
  );
  assert.throws(() => buildDevServerUrl({ host: "macbook-pro.tail47d5c7.ts.net", protocol: "http" }));
  assert.throws(() => parsePort("0", 5190));
  assert.throws(() => parsePort("70000", 5190));
  assert.throws(() => parsePort("abc", 5190));
});

test("resolveSourceRepo picks valid source.txt checkout and falls back otherwise", () => {
  const chosen = resolveSourceRepo({
    defaultRepo: "/repo/main",
    sourceFile: "/tmp/source.txt",
    readFileSync: () => "# comment\n/repo/worktree-a\n",
    existsSync: (p) => p === path.join("/repo/worktree-a", "phone.html"),
  });
  assert.equal(chosen, path.resolve("/repo/worktree-a"));

  const fallback = resolveSourceRepo({
    defaultRepo: "/repo/main",
    sourceFile: "/tmp/source.txt",
    readFileSync: () => "/repo/missing\n",
    existsSync: () => false,
  });
  assert.equal(fallback, path.resolve("/repo/main"));
});

test("rewritePhoneRootUrl maps root and index.html to phone.html while keeping query params", () => {
  assert.equal(rewritePhoneRootUrl("/"), "/phone.html");
  assert.equal(rewritePhoneRootUrl("/index.html"), "/phone.html");
  assert.equal(rewritePhoneRootUrl("/?room=abc"), "/phone.html?room=abc");
  assert.equal(rewritePhoneRootUrl("/index.html?x=1"), "/phone.html?x=1");
  assert.equal(rewritePhoneRootUrl("/src/phone/main.tsx"), "/src/phone/main.tsx");
});

test("createPhoneHmrViteConfig binds 127.0.0.1, sets Tailscale wss, and clears legacy server.hmr", () => {
  const cfg = createPhoneHmrViteConfig({
    repo: "/tmp/wt",
    mainRepo: "/tmp/main",
    host: "macbook-pro.tail47d5c7.ts.net",
    localPort: 5190,
    tsPort: 8443,
  });
  assert.equal(cfg.server.host, "127.0.0.1");
  assert.equal(cfg.server.port, 5190);
  assert.equal(cfg.server.origin, "https://macbook-pro.tail47d5c7.ts.net:8443");
  assert.deepEqual(cfg.server.ws, {
    protocol: "wss",
    host: "macbook-pro.tail47d5c7.ts.net",
    clientPort: 8443,
  });

  const legacyUserConfig = { server: { hmr: { host: "127.0.0.1" } } };
  cfg.plugins[0].config(legacyUserConfig);
  assert.equal(legacyUserConfig.server.hmr, true);

  const httpsCfg = createPhoneHmrViteConfig({
    repo: "/tmp/wt",
    mainRepo: "/tmp/main",
    host: "macbook-pro.tail47d5c7.ts.net",
    https: { key: Buffer.from("k"), cert: Buffer.from("c") },
  });
  assert.deepEqual(httpsCfg.server.https, { key: Buffer.from("k"), cert: Buffer.from("c") });
});

test("ensureLoopbackCert generates and reuses a loopback TLS certificate", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "apex-phone-hmr-cert-"));
  try {
    const first = ensureLoopbackCert(dir);
    assert.match(first.key.toString("utf8"), /BEGIN PRIVATE KEY/);
    assert.match(first.cert.toString("utf8"), /BEGIN CERTIFICATE/);
    const second = ensureLoopbackCert(dir, {
      execFile: () => { throw new Error("should reuse cached loopback cert"); },
    });
    assert.equal(Buffer.compare(first.cert, second.cert), 0);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("parseArgs parses CLI flags and env defaults", () => {
  const parsed = parseArgs(
    ["url", "--host", "mac.tail1.ts.net", "--ts-port", "9443"],
    {},
  );
  assert.equal(parsed.command, "url");
  assert.equal(parsed.host, "mac.tail1.ts.net");
  assert.equal(parsed.tsPort, 9443);
});

test("iOS Stable and Nightly project configs default APEX_DEV_SERVER_URL to empty and guard Dev HMR", () => {
  const infoPlist = fs.readFileSync(path.join(REPO, "iphone/App/App/Info.plist"), "utf8");
  assert.match(infoPlist, /<key>APEXDevServerURL<\/key>\s*<string>\$\(APEX_DEV_SERVER_URL\)<\/string>/);

  const pbxproj = fs.readFileSync(path.join(REPO, "iphone/App/App.xcodeproj/project.pbxproj"), "utf8");
  const matches = pbxproj.match(/APEX_DEV_SERVER_URL = "";/g) ?? [];
  assert.equal(matches.length, 4, "expected empty APEX_DEV_SERVER_URL in Debug, Release, Debug-Nightly, Release-Nightly");

  const sceneDelegate = fs.readFileSync(path.join(REPO, "iphone/App/App/SceneDelegate.swift"), "utf8");
  assert.match(sceneDelegate, /#if DEBUG[\s\S]*enum DevServerConfig/);
  assert.match(sceneDelegate, /dev\.apexdeck\.phone\.vpstest/);
  assert.match(sceneDelegate, /descriptor\.errorPath = "index\.html"/);
  assert.match(sceneDelegate, /class ApexDevTrustPlugin/);
});
