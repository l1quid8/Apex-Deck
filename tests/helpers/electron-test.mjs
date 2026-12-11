import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

// Loaded in front of every scenario's main script. It timestamps what the
// Electron side is doing (page loads, reloads, crashes, renderer calls still
// waiting for an answer) into the scenario's output, so a scenario that hangs
// says where it stopped instead of failing as a bare "exited null".
const TRACER = String.raw`
const { app } = require('electron');
const t0 = Date.now();
const log = (...parts) => process.stdout.write('[trace +' + ((Date.now() - t0) / 1000).toFixed(1) + 's] ' + parts.join(' ') + '\n');
const short = (text) => { text = String(text).replace(/\s+/g, ' '); return text.length > 160 ? text.slice(0, 160) + '…' : text; };
const pending = new Map();
let next = 0;
const contents = new Set();
let netstatDone = false;
app.on('ready', () => {
  log('app ready');
  const { session } = require('electron');
  const f = { urls: ['http://*/*'] };
  const main = (d) => d.resourceType === 'mainFrame' || d.resourceType === 'subFrame';
  session.defaultSession.webRequest.onBeforeSendHeaders(f, (d, cb) => { if (main(d)) log('request', d.resourceType, short(d.url)); cb({}); });
  session.defaultSession.webRequest.onResponseStarted(f, (d) => { if (main(d)) log('response', d.statusCode, 'from', d.ip || '?', short(d.url)); });
  session.defaultSession.webRequest.onErrorOccurred(f, (d) => { if (main(d)) log('request error', d.error, 'ip', d.ip || '?', short(d.url)); });
});
app.on('child-process-gone', (_e, d) => log('child process gone', d.type, d.reason, d.exitCode));
app.on('render-process-gone', (_e, wc, d) => log('renderer gone wc' + wc.id, d.reason, d.exitCode));
app.on('web-contents-created', (_e, wc) => {
  const id = 'wc' + wc.id;
  contents.add(wc);
  log(id, 'created', wc.getType());
  wc.on('destroyed', () => { contents.delete(wc); log(id, 'destroyed'); });
  wc.on('did-start-navigation', (d) => { if (d.isMainFrame && !d.isSameDocument) log(id, 'navigate', short(d.url)); });
  wc.on('did-finish-load', () => log(id, 'loaded'));
  wc.on('did-fail-load', (_e, code, desc, url, main) => { if (main) log(id, 'load failed', code, desc, short(url)); });
  wc.on('unresponsive', () => log(id, 'unresponsive'));
  wc.on('responsive', () => log(id, 'responsive'));
  wc.on('console-message', (d) => { const m = String(d.message ?? ''); if (/\[vite\]|reload/i.test(m)) log(id, 'console', short(m)); });
  const execute = wc.executeJavaScript;
  wc.executeJavaScript = function (code, ...rest) {
    const call = ++next;
    pending.set(call, { id, code, at: Date.now() });
    const done = () => pending.delete(call);
    return execute.call(this, code, ...rest).then((v) => { done(); return v; }, (e) => { done(); throw e; });
  };
});
setInterval(() => {
  const now = Date.now();
  for (const p of pending.values()) if (now - p.at > 5000) log(p.id, 'executeJavaScript waiting ' + Math.round((now - p.at) / 1000) + 's:', short(p.code));
  for (const wc of contents) if (!wc.isDestroyed()) {
    log('wc' + wc.id, 'state', 'loading=' + wc.isLoading(), 'crashed=' + wc.isCrashed(), short(wc.getURL()));
    // A page stuck loading: show who holds the port it is waiting on.
    if (!netstatDone && wc.isLoading() && now - t0 > 15000) {
      netstatDone = true;
      try {
        const cmd = process.platform === 'win32' ? 'netstat -ano -p TCP & netstat -ano -p TCPv6' : 'netstat -an';
        const out = require('node:child_process').execSync(cmd, { encoding: 'utf8', timeout: 5000, shell: process.platform === 'win32' ? 'cmd.exe' : '/bin/sh' });
        log('netstat (LISTENING and this process):');
        for (const line of out.split(/\r?\n/)) if (/LISTEN/i.test(line)) process.stdout.write('  ' + line.trim() + '\n');
      } catch (e) { log('netstat failed', e.message); }
    }
  }
}, 10000).unref();
`;

/** Spawn args that run `main` behind the tracer, with process.argv unchanged. */
function tracedMain(main, temp) {
  const tracer = path.join(path.dirname(main), `electron-trace-${path.basename(main)}.cjs`);
  const load = main.endsWith('.mjs')
    ? `import(require('node:url').pathToFileURL(${JSON.stringify(main)}).href).catch((e) => { console.error(e); process.exit(1); });`
    : `require(${JSON.stringify(main)});`;
  fs.writeFileSync(tracer, `${TRACER}\nprocess.argv[1] = ${JSON.stringify(main)};\n${load}\n`);
  return tracer;
}

/**
 * Run an Electron main script and resolve with its exit code and captured
 * stdout + stderr.
 *
 * These are heavyweight smoke tests: each run boots a real Chromium and, for
 * most suites, a fresh Vite dependency cache, so the first launch on a loaded
 * machine can outlive a fixed timer (a Chromium page load that is still in
 * flight when the timer fires is indistinguishable from a hang). A child still
 * alive at timeoutMs is SIGKILLed and the whole scenario retried against the
 * now-warm cache; a nonzero exit from a load-induced gesture/geometry flake is
 * retried once too. A real regression fails every attempt, so the test still
 * fails — just after the retries. Each attempt gets its own --user-data-dir so
 * a SIGKILLed Chromium's stale profile lock never blocks the next attempt.
 */
export async function runElectronScenario(electron, main, temp, { timeoutMs = 60000, attempts = 2, env: scenarioEnv = process.env } = {}) {
  // An empty ELECTRON_RUN_AS_NODE is not the same as a missing one. On Windows an
  // empty value still arrives as a set variable, so Electron boots in Node mode
  // and every scenario dies at its first `require('electron')` (79 failures on
  // run 40233880246, 45 of them this). Deleting the key unsets it everywhere.
  const env = { ...scenarioEnv };
  delete env.ELECTRON_RUN_AS_NODE;
  let last = { code: null, output: '' };
  for (let attempt = 1; attempt <= attempts; attempt++) {
    if (attempt > 1) await new Promise((r) => setTimeout(r, 250 * attempt));
    // Animation tests exercise a normal-motion app.
    // Hosted Windows runners otherwise inherit disabled desktop animations;
    // individual accessibility scenarios still override motion through CDP.
    const child = spawn(electron, [tracedMain(main, temp), '--force-prefers-no-reduced-motion', '--user-data-dir=' + path.join(temp, 'profile-' + attempt)], {
      env, stdio: ['ignore', 'pipe', 'pipe'],
    });
    let output = '';
    child.stdout.on('data', bytes => output += bytes);
    child.stderr.on('data', bytes => output += bytes);
    last = await new Promise((resolve) => {
      const timer = setTimeout(() => {
        // Say where it stopped now: the test's own timeout may already have
        // failed it, and then the assertion carrying `output` never prints.
        console.log(`[electron scenario] attempt ${attempt}/${attempts} still running after ${timeoutMs} ms; killing it. Its output:\n${output.slice(-8000)}`);
        child.kill('SIGKILL');
      }, timeoutMs);
      // A failed spawn is not a scenario result: on Windows the runner holds
      // electron.exe open while it unpackages it, and a second look succeeds.
      // Report it as a failed attempt so the retry above gets its chance.
      child.on('error', (error) => { clearTimeout(timer); resolve({ code: null, output: output + String(error) }); });
      child.on('exit', code => { clearTimeout(timer); resolve({ code, output }); });
    });
    if (last.code === 0 || attempt === attempts) break;
    console.log(`[electron scenario] attempt ${attempt}/${attempts} exited ${last.code}; retrying. Its output:\n${last.output.slice(-8000)}`);
  }
  return last;
}
