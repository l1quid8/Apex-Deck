// Scratch: what typing costs with long threads open. node scripts/measure-typing.mjs [--profile]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const CASES = (process.env.CASES ?? '60,300,1000,300+doc').split(',').map((c) => ({ name: c, count: parseInt(c, 10), doc: c.includes('doc') }));
const reply = (n) => `## Step ${n}: the sync path

I looked at \`src/sync/engine.ts\` and \`src/sync/queue.ts\`. The retry **doubles** each time, which is why the second run felt slow.

- The queue drains one item at a time, so a slow item holds the rest back.
- \`flushPending()\` runs on every event, even when nothing changed.
- Two callers of [the docs](https://example.com/docs/${n}) disagree about who owns the lock.

\`\`\`ts
export function flush(items: Item[]) {
  for (const item of items) {
    if (item.dirty) write(item.path, item.body);
  }
}
\`\`\`

| Case | Before | After |
| --- | --- | --- |
| Small folder | 120 ms | 40 ms |
| Large folder | 2.4 s | 310 ms |

Next I will run the tests again and check the numbers for case ${n}.`;
const START = Date.UTC(2026, 0, 1);
const pretendHost = {
  name: 'pretend-host', enforce: 'pre',
  transform(code, id) {
    if (!id.replaceAll('\\', '/').endsWith('/src/backend.ts')) return;
    const at = 'Promise.resolve(demoBackend())';
    if (!code.includes(at)) throw new Error('no demo backend');
    return `${code.replace(at, 'Promise.resolve(pretendHost(demoBackend()))')}
function pretendHost(backend: any): any {
  const count = Number(localStorage.getItem('measure.count'));
  const reply = ${reply.toString()};
  const transcript = Array.from({ length: count }, (_, seq) => ({ seq, at: ${START} + seq * 60000,
    ...(seq % 2 ? { speaker: { kind: 'bot', id: 'bot' }, text: reply(seq) } : { speaker: { kind: 'human' }, text: 'Please look at case ' + seq + ' and tell me what changed.' }) }));
  const bot = { id: 'bot', display_name: 'Builder', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['ok'] } };
  const snapshot = { participants: [bot], options: { policy: 'mention', max_bot_hops: 0 }, changes: [], transcript };
  (window as any).targets = 0;
  return { ...backend, roomTargets: async (...a: any[]) => { (window as any).targets++; await new Promise((r) => setTimeout(r, 5)); return ['bot']; },
    roomState: async () => ({ snapshot, active: [], approvals: [], questions: [], mounts: [] }), onRoomEvent: async () => () => {} };
}`;
  },
};

async function inElectron() {
  const { app, BrowserWindow } = await import('electron');
  const { url, profile } = JSON.parse(process.env.APEX_MEASURE);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  app.on('window-all-closed', () => {});
  await app.whenReady();
  const rows = {};
  for (const test of CASES) {
    const win = new BrowserWindow({ width: 1900, height: 1000, enableLargerThanScreen: true, webPreferences: { contextIsolation: true, sandbox: true, backgroundThrottling: false } });
    win.setContentSize(1900, 1000);
    const run = (code) => win.webContents.executeJavaScript(`(async()=>{${code}})()`);
    const shot = async (name) => { if (process.env.SHOTS) { fs.mkdirSync(process.env.SHOTS, { recursive: true }); fs.writeFileSync(path.join(process.env.SHOTS, `${test.name}-${name}.png`), (await win.webContents.capturePage()).toPNG()); } };
    const session = {
      version: 1, canvasVersion: 1, workspaces: [{ id: 'w', name: 'Sample', path: '' }], activeWorkspace: 'w', focusedPane: 'a', section: 'threads',
      panes: ['a', 'b'].map((id) => ({ id, workspaceId: 'w', kind: 'chat', title: `Thread ${id}` })), profiles: [], profileRevision: 0,
      arrangements: { ':threads': { mode: 'vertical', order: ['a', 'b'], zoom: 1, focusShare: 0.5 } },
      rightPanel: test.doc ? { open: true, tabs: [{ id: 'artifacts', kind: 'artifacts', title: 'Artifacts', openedAt: 1, usedAt: 1 }], active: 'artifacts' } : { open: false, tabs: [], active: 'dashboard' },
    };
    const doc = { version: 1, artifacts: [{ id: 'art', title: 'Brief', kind: 'markdown', versions: [{ n: 1, source: Array.from({ length: 40 }, (_, i) => reply(i)).join('\n\n'), by: 'bot', seq: 1, at: START }] }] };
    await win.loadURL(`${url}branding/mark.svg`);
    await run(`localStorage.clear();localStorage.setItem('measure.count','${test.count}');localStorage.setItem('apex-deck.demo.session.v1',${JSON.stringify(JSON.stringify(session))});${test.doc ? `for(const id of ['a','b'])localStorage.setItem('apex-deck.demo.artifacts.'+id,${JSON.stringify(JSON.stringify(doc))});` : ''}`);
    await win.loadURL(url);
    for (let i = 0; i < 600 && await run('return document.querySelectorAll(".message-row").length') < test.count * 2; i++) await sleep(50);
    const shown = await run('return [document.querySelectorAll(".message-row").length, document.querySelectorAll(".md-code").length, document.querySelectorAll(".artifacts-panel .md").length]');
    await sleep(3000);
    const debug = win.webContents.debugger;
    debug.attach('1.3');
    await debug.sendCommand('Performance.enable');
    await debug.sendCommand('Emulation.setFocusEmulationEnabled', { enabled: true });
    const metrics = async () => Object.fromEntries((await debug.sendCommand('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    const press = (ch) => debug.sendCommand('Input.dispatchKeyEvent', { type: 'keyDown', text: ch, unmodifiedText: ch, key: ch }).then(() => debug.sendCommand('Input.dispatchKeyEvent', { type: 'keyUp', key: ch }));
    const field = 'document.querySelector("textarea[aria-label=\\"Message the room\\"]")';
    await run(`${field}.focus();window.lat=[];addEventListener('input',e=>{const t=e.timeStamp;requestAnimationFrame(()=>{const c=new MessageChannel();c.port1.onmessage=()=>lat.push(performance.now()-t);c.port2.postMessage(0);});},true);
      window.gap=0;window.frames=0;let last=performance.now();const tick=()=>{const n=performance.now();if(n-last>gap)gap=n-last;last=n;frames++;requestAnimationFrame(tick);};requestAnimationFrame(tick);
      window.long=[];new PerformanceObserver(l=>l.getEntries().forEach(e=>long.push(e.duration))).observe({type:'longtask'});`);
    await press('H'); await sleep(1500);
    // Human speed: a key every 100 ms.
    const words = 'ello there please look at the way this works now ';
    await run('lat.length=0;gap=0;long.length=0;targets=0');
    let m0 = await metrics();
    for (const ch of words) { const at = Date.now(); void press(ch); await sleep(Math.max(0, 100 - (Date.now() - at))); }
    await sleep(1500);
    let m1 = await metrics();
    const human = await run(`const s=[...lat].sort((a,b)=>a-b);return {median:s[s.length>>1],worst:s.at(-1),length:${field}.value.length,longest:Math.max(0,...long),targets}`);
    const per = (key) => ((m1[key] - m0[key]) / words.length * 1000).toFixed(1);
    const row = rows[test.name] = { shown: shown.join('/'), 'key to paint ms': human.median.toFixed(0), 'worst key': human.worst.toFixed(0), 'main ms/key': per('TaskDuration'), script: per('ScriptDuration'), layout: per('LayoutDuration'), style: per('RecalcStyleDuration'), 'long task': human.longest.toFixed(0), 'asks/key': (human.targets / words.length).toFixed(1) };
    await shot('typed');
    if (process.argv.includes('--trace')) {
      const { contentTracing } = await import('electron');
      await contentTracing.startRecording({ included_categories: ['devtools.timeline', 'blink', 'disabled-by-default-devtools.timeline', 'disabled-by-default-devtools.timeline.invalidationTracking', 'disabled-by-default-blink.debug.layout'] });
      for (let i = 0; i < 20; i++) { void press('x'); await sleep(100); }
      const file = await contentTracing.stopRecording();
      const events = JSON.parse(fs.readFileSync(file, 'utf8')).traceEvents.filter((e) => e.pid === win.webContents.getOSProcessId());
      const sums = new Map(), why = new Map(); let elements = 0, layouts = [];
      for (const e of events) {
        if (e.ph === 'X' && e.dur) { const at = sums.get(e.name) ?? [0, 0]; sums.set(e.name, [at[0] + e.dur / 1000, at[1] + 1]); }
        if (e.name === 'UpdateLayoutTree') elements += e.args.elementCount ?? 0;
        if (e.name === 'Layout' && e.args.beginData) layouts.push(`${e.args.beginData.dirtyObjects}/${e.args.beginData.totalObjects}`);
        if (/Invalidat/.test(e.name) && e.args.data) { const d = e.args.data; const key = [e.name, d.nodeName, d.reason, d.extraData, d.selectorPart, d.invalidatedSelectorId, d.changedAttribute ?? d.changedClass ?? d.changedPseudo].filter(Boolean).join(' | '); why.set(key, (why.get(key) ?? 0) + 1); }
      }
      console.log(`\n${test.name}: trace of 20 keys. elements restyled ${elements}, layouts ${layouts.slice(0, 12).join(' ')}`);
      for (const [name, [ms, n]] of [...sums].sort((x, y) => y[1][0] - x[1][0]).slice(0, 30)) console.log(`  TRACE ${(ms / 20).toFixed(2).padStart(8)} ms/key ${(n / 20).toFixed(1)}x  ${name}`);
      for (const [key, n] of [...why].sort((x, y) => y[1] - x[1]).slice(0, 25)) console.log(`  WHY ${n}  ${key}`);
    }
    // A burst, as an automated typist sends it: 336 characters at once.
    await run(`gap=0;long.length=0;window.start=performance.now();window.total=${field}.value.length+336;window.done=new Promise(r=>{const see=()=>{if(${field}.value.length>=total){const c=new MessageChannel();c.port1.onmessage=()=>r(performance.now()-start);c.port2.postMessage(0);}else requestAnimationFrame(see);};see();});return 0`);
    if (profile) { await debug.sendCommand('Profiler.enable'); await debug.sendCommand('Profiler.start'); }
    const burst = Array.from({ length: 336 }, (_, i) => press(i % 6 === 5 ? ' ' : 'abcde'[i % 6]));
    await Promise.all(burst);
    row['burst done s'] = (await run('return await done') / 1000).toFixed(2);
    await sleep(100);
    row['burst frozen s'] = (await run('return gap') / 1000).toFixed(2);
    await shot('burst');
    if (profile) {
      const { profile: { nodes, samples, timeDeltas, startTime, endTime } } = await debug.sendCommand('Profiler.stop');
      const byId = new Map(nodes.map((node) => [node.id, node])), parent = new Map(nodes.flatMap((node) => (node.children ?? []).map((child) => [child, node.id])));
      const total = new Map(), self = new Map();
      samples.forEach((id, i) => {
        const names = new Set(); const own = byId.get(id).callFrame.functionName; self.set(own, (self.get(own) ?? 0) + timeDeltas[i]);
        for (let at = id; at !== undefined; at = parent.get(at)) names.add(byId.get(at).callFrame.functionName);
        for (const fn of names) if (fn) total.set(fn, (total.get(fn) ?? 0) + timeDeltas[i]);
      });
      for (const [title, map] of [['with what it calls', total], ['itself', self]]) {
        console.log(`\n${test.name}: burst, time in each function ${title}`);
        for (const [fn, time] of [...map].sort((a, b) => b[1] - a[1]).slice(0, 35)) console.log(`  ${(time / (endTime - startTime) * 100).toFixed(1).padStart(5)}%  ${fn || '(anonymous)'}`);
      }
    }
    // Opening the second long thread from the sidebar, with only the first on screen.
    debug.detach();
    win.destroy();
    console.table({ [test.name]: row });
  }
  console.table(rows);
  app.exit(0);
}

async function main() {
  const { build, preview } = await import('vite');
  const { default: electron } = await import('electron');
  process.chdir(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'));
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-measure-'));
  let server;
  try {
    await build({ logLevel: 'error', plugins: [pretendHost], build: { outDir: path.join(temp, 'dist'), emptyOutDir: true, minify: false } });
    server = await preview({ logLevel: 'error', build: { outDir: path.join(temp, 'dist') }, preview: { port: 0, host: 'localhost' } });
    const env = { ...process.env, APEX_MEASURE: JSON.stringify({ url: `http://localhost:${server.httpServer.address().port}/`, profile: process.argv.includes('--profile') }) };
    delete env.ELECTRON_RUN_AS_NODE;
    const child = spawn(electron, [fileURLToPath(import.meta.url), '--force-prefers-no-reduced-motion', `--user-data-dir=${path.join(temp, 'profile')}`], { stdio: 'inherit', env });
    process.exitCode = await new Promise((resolve) => child.on('exit', (code) => resolve(code ?? 1)));
  } finally {
    await server?.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}
(process.versions.electron ? inElectron() : main()).catch(async (error) => {
  console.error(error); process.exitCode = 1;
  if (process.versions.electron) (await import('electron')).app.exit(1);
});
