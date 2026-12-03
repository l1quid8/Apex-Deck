#!/usr/bin/env node
// Dev-only Vite HMR server + URL helper for the separate iPhone Dev app
// (`dev.apexdeck.phone.vpstest`) over private Tailscale Serve.
//
// Usage:
//   node scripts/iphone-dev-hmr.mjs serve [--source-file <path>] [--host <ts-host>] [--port 5190] [--ts-port 8443] [--tailscale-serve]
//   node scripts/iphone-dev-hmr.mjs url   [--host <ts-host>] [--ts-port 8443]

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const DEFAULT_LOCAL_PORT = 5190;
const DEFAULT_TS_PORT = 8443;
const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

export function parsePort(raw, fallback, label = "port") {
  if (raw === undefined || raw === null || String(raw).trim() === "") return fallback;
  const text = String(raw).trim();
  if (!/^\d+$/.test(text)) throw new Error(`Invalid ${label}: ${raw}`);
  const value = Number(text);
  if (!Number.isInteger(value) || value < 1 || value > 65535) {
    throw new Error(`Invalid ${label}: ${raw}`);
  }
  return value;
}

export function normalizeAllowedHost(raw) {
  const host = String(raw ?? "").trim().replace(/\.$/, "").toLowerCase();
  if (!host || /[\s/@:?#]/.test(host)) {
    throw new Error(`Invalid dev HMR host: ${raw}`);
  }
  const isLocal = host === "localhost" || host === "127.0.0.1";
  const isTailscale = host.endsWith(".ts.net") && host.length > ".ts.net".length && !host.startsWith(".");
  if (!isLocal && !isTailscale) {
    throw new Error(`Dev HMR host must be a *.ts.net Tailscale hostname or localhost (got ${host})`);
  }
  return host;
}

export function resolveTailscaleHost({ explicitHost, execFile = execFileSync } = {}) {
  if (explicitHost && String(explicitHost).trim()) {
    return normalizeAllowedHost(explicitHost);
  }
  let stdout;
  try {
    stdout = execFile("tailscale", ["status", "--json"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new Error(`Could not detect Tailscale hostname via \`tailscale status --json\`: ${detail}`);
  }
  let parsed;
  try {
    parsed = JSON.parse(stdout);
  } catch {
    throw new Error("Could not parse `tailscale status --json` output.");
  }
  const dnsName = parsed?.Self?.DNSName;
  if (typeof dnsName !== "string" || !dnsName.trim()) {
    throw new Error("Tailscale status did not report Self.DNSName. Enable MagicDNS or pass --host.");
  }
  return normalizeAllowedHost(dnsName);
}

export function buildDevServerUrl({ host, tsPort = DEFAULT_TS_PORT, protocol = "https" }) {
  const normalizedHost = normalizeAllowedHost(host);
  const scheme = String(protocol).toLowerCase();
  const isLocal = normalizedHost === "localhost" || normalizedHost === "127.0.0.1";
  if (scheme !== "https" && !(scheme === "http" && isLocal)) {
    throw new Error(`Protocol ${scheme} is not allowed for host ${normalizedHost}`);
  }
  const port = parsePort(tsPort, DEFAULT_TS_PORT, "Tailscale port");
  const defaultPort = scheme === "https" ? 443 : 80;
  return `${scheme}://${normalizedHost}${port === defaultPort ? "" : `:${port}`}`;
}

export function resolveSourceRepo({ defaultRepo = REPO_ROOT, sourceFile, existsSync = fs.existsSync, readFileSync = fs.readFileSync } = {}) {
  const fallback = path.resolve(defaultRepo);
  if (!sourceFile) return fallback;
  try {
    const lines = readFileSync(sourceFile, "utf8").split(/\r?\n/);
    const first = lines.map((line) => line.trim()).find((line) => line && !line.startsWith("#"));
    if (first && existsSync(path.join(first, "phone.html"))) {
      return path.resolve(first);
    }
  } catch {
    // Fall back to the default checkout when sourceFile is absent or unreadable.
  }
  return fallback;
}

export function rewritePhoneRootUrl(url) {
  if (typeof url !== "string") return url;
  const queryAt = url.indexOf("?");
  const pathname = queryAt === -1 ? url : url.slice(0, queryAt);
  const query = queryAt === -1 ? "" : url.slice(queryAt);
  if (pathname === "/" || pathname === "/index.html") {
    return `/phone.html${query}`;
  }
  return url;
}

export function ensureLoopbackCert(certDir, { execFile = execFileSync } = {}) {
  const keyPath = path.join(certDir, "loopback-key.pem");
  const certPath = path.join(certDir, "loopback-cert.pem");
  if (!fs.existsSync(keyPath) || !fs.existsSync(certPath)) {
    fs.mkdirSync(certDir, { recursive: true, mode: 0o700 });
    execFile(
      "openssl",
      [
        "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
        "-nodes", "-days", "365",
        "-subj", "/CN=127.0.0.1",
        "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost",
        "-keyout", keyPath,
        "-out", certPath,
      ],
      { stdio: ["ignore", "ignore", "pipe"] },
    );
    fs.chmodSync(keyPath, 0o600);
  }
  return {
    key: fs.readFileSync(keyPath),
    cert: fs.readFileSync(certPath),
  };
}

export function createPhoneHmrViteConfig({
  repo,
  mainRepo = REPO_ROOT,
  host,
  localPort = DEFAULT_LOCAL_PORT,
  tsPort = DEFAULT_TS_PORT,
  protocol = "https",
  cacheDir,
  https,
}) {
  const resolvedRepo = path.resolve(repo);
  const resolvedMain = path.resolve(mainRepo);
  const devUrl = buildDevServerUrl({ host, tsPort, protocol });
  const normalizedHost = normalizeAllowedHost(host);
  const resolvedLocalPort = parsePort(localPort, DEFAULT_LOCAL_PORT, "local port");
  const resolvedTsPort = parsePort(tsPort, DEFAULT_TS_PORT, "Tailscale port");
  const wsProtocol = devUrl.startsWith("https://") ? "wss" : "ws";
  const allowDirs = [...new Set([resolvedRepo, resolvedMain])];

  return {
    root: resolvedRepo,
    configFile: path.join(resolvedRepo, "vite.config.ts"),
    cacheDir: cacheDir ?? path.join(os.homedir(), "Library/Caches/apex-phone-hmr-vite", path.basename(resolvedRepo)),
    clearScreen: false,
    server: {
      host: "127.0.0.1",
      port: resolvedLocalPort,
      strictPort: true,
      allowedHosts: [".ts.net", "localhost"],
      fs: { allow: allowDirs },
      origin: devUrl,
      ...(https ? { https } : {}),
      ws: { protocol: wsProtocol, host: normalizedHost, clientPort: resolvedTsPort },
    },
    plugins: [
      {
        name: "apex-phone-hmr-config",
        config(userConfig) {
          // Clear legacy `server.hmr` host overrides from older worktree checkouts
          // so Vite 8 uses our Tailscale `server.ws` settings without warnings.
          if (userConfig.server && typeof userConfig.server.hmr === "object" && userConfig.server.hmr !== null) {
            userConfig.server.hmr = true;
          }
        },
        configureServer(server) {
          server.middlewares.use((req, _res, next) => {
            if (req.url) req.url = rewritePhoneRootUrl(req.url);
            next();
          });
        },
      },
    ],
  };
}

export function parseArgs(argv, env = process.env) {
  const args = [...argv];
  let command = "serve";
  if (args[0] && !args[0].startsWith("-")) {
    command = args.shift();
  }
  const opts = {
    command,
    host: env.APEX_PHONE_HMR_HOST,
    localPort: parsePort(env.APEX_PHONE_HMR_PORT, DEFAULT_LOCAL_PORT, "APEX_PHONE_HMR_PORT"),
    tsPort: parsePort(env.APEX_PHONE_HMR_TS_PORT, DEFAULT_TS_PORT, "APEX_PHONE_HMR_TS_PORT"),
    sourceFile: env.APEX_PHONE_HMR_SOURCE_FILE,
    repo: env.APEX_PHONE_HMR_REPO,
    tailscaleServe: false,
    protocol: "https",
  };
  for (let i = 0; i < args.length; i += 1) {
    const flag = args[i];
    if (flag === "--host") opts.host = args[++i];
    else if (flag === "--port") opts.localPort = parsePort(args[++i], DEFAULT_LOCAL_PORT, "--port");
    else if (flag === "--ts-port") opts.tsPort = parsePort(args[++i], DEFAULT_TS_PORT, "--ts-port");
    else if (flag === "--source-file") opts.sourceFile = args[++i];
    else if (flag === "--repo") opts.repo = args[++i];
    else if (flag === "--tailscale-serve") opts.tailscaleServe = true;
    else if (flag === "--http") opts.protocol = "http";
    else throw new Error(`Unknown argument: ${flag}`);
  }
  return opts;
}

async function runCli() {
  const opts = parseArgs(process.argv.slice(2));
  const host = resolveTailscaleHost({ explicitHost: opts.host });
  const devUrl = buildDevServerUrl({ host, tsPort: opts.tsPort, protocol: opts.protocol });

  if (opts.command === "url") {
    console.log(devUrl);
    return;
  }

  if (opts.command !== "serve") {
    throw new Error(`Unknown command: ${opts.command}. Use \`serve\` or \`url\`.`);
  }

  const repo = opts.repo
    ? path.resolve(opts.repo)
    : resolveSourceRepo({ defaultRepo: REPO_ROOT, sourceFile: opts.sourceFile });

  const useLoopbackHttp2 = opts.protocol === "https";
  const certDir = path.join(os.homedir(), "Library/Caches/apex-phone-hmr-vite");
  const https = useLoopbackHttp2 ? ensureLoopbackCert(certDir) : undefined;
  const upstreamTarget = useLoopbackHttp2
    ? `https+insecure://127.0.0.1:${opts.localPort}`
    : `http://127.0.0.1:${opts.localPort}`;

  if (opts.tailscaleServe) {
    execFileSync(
      "tailscale",
      ["serve", "--bg", "--https", String(opts.tsPort), upstreamTarget],
      { stdio: "inherit" },
    );
  }

  process.chdir(repo);
  const viteEntry = path.join(repo, "node_modules/vite/dist/node/index.js");
  if (!fs.existsSync(viteEntry)) {
    throw new Error(`Vite not found at ${viteEntry}. Install dependencies in ${repo} first.`);
  }
  const { createServer } = await import(pathToFileURL(viteEntry).href);
  const config = createPhoneHmrViteConfig({
    repo,
    mainRepo: REPO_ROOT,
    host,
    localPort: opts.localPort,
    tsPort: opts.tsPort,
    protocol: opts.protocol,
    https,
  });

  console.log(`serving ${repo}`);
  const server = await createServer(config);
  await server.listen();
  console.log(`phone HMR local: ${server.resolvedUrls?.local?.[0] ?? `${useLoopbackHttp2 ? "https" : "http"}://127.0.0.1:${opts.localPort}/`}`);
  console.log(`phone HMR tailnet: ${devUrl}/`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runCli().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
}
