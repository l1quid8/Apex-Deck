#!/usr/bin/env node
// What three busy chats cost the desktop window, on this machine.
//
//   node scripts/measure-busy-chats.mjs            a table
//   node scripts/measure-busy-chats.mjs --profile  also where the script time goes
//   node scripts/measure-busy-chats.mjs --browser  with a Preview docked beside them
//
// Builds the real App as a release does, with a pretend host: three threads of
// 60 messages, each with one agent at work. "working" has nothing arriving, so
// it is the cost of the animations alone. "streaming" adds 25 pieces of text a
// second to every chat, with a finished reply every few seconds. Nothing here
// talks to a real host, agent or account. The window has to stay in view.
//
// 100% is one core. Compare runs from one machine only, at the same display rate.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const ROOMS = ['a', 'b', 'c'];
const DOCKED = process.argv.includes('--browser');
const PANES = DOCKED ? [...ROOMS, 'p'] : ROOMS;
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
const transcript = Array.from({ length: 60 }, (_, seq) => ({
  seq, at: START + seq * 60_000,
  ...(seq % 2 ? { speaker: { kind: 'bot', id: 'bot' }, text: reply(seq) } : { speaker: { kind: 'human' }, text: `Please look at case ${seq} and tell me what changed.` }),
}));
const session = {
  version: 1, canvasVersion: 1, workspaces: [{ id: 'w', name: 'Sample', path: '' }], activeWorkspace: 'w', focusedPane: 'a', section: 'threads',
  panes: PANES.map((id) => id === 'p' ? { id, workspaceId: 'w', kind: 'preview', deck: 'threads', title: 'Preview', url: 'http://localhost:3000/' } : { id, workspaceId: 'w', kind: 'chat', title: `Thread ${id}` }), profiles: [], profileRevision: 0,
  arrangements: { ':threads': { mode: 'vertical', order: PANES, zoom: 1, focusShare: 0.58 } }, rightPanel: { open: false, tabs: [], active: 'dashboard' },
};

/** The App's own browser backend, holding these threads and handing the page an emit(). */
const pretendHost = {
  name: 'pretend-host', enforce: 'pre',
  transform(code, id) {
    if (!id.replaceAll('\\', '/').endsWith('/src/backend.ts')) return;
    const at = 'Promise.resolve(demoBackend())';
    if (!code.includes(at)) throw new Error('src/backend.ts no longer builds its browser backend the way this script expects');
    return `${code.replace(at, 'Promise.resolve(pretendHost(demoBackend()))')}
function pretendHost(backend: any): any {
  const listeners = new Set<any>();
  (window as any).emit = (room: string, event: any) => listeners.forEach((cb) => cb(room, event));
  const bot = { id: 'bot', display_name: 'Builder', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['ok'] } };
  const snapshot = { participants: [bot], options: { policy: 'mention', max_bot_hops: 0 }, changes: [], transcript: ${JSON.stringify(transcript)} };
  const docked = { show: async () => {}, bounds() {}, hide: async () => null, navigate: async () => {}, reload: async () => {}, back: async () => {}, forward: async () => {}, close: async () => {}, onState: () => () => {}, zoom: () => 1 };
  return { ...backend, ...(${DOCKED} ? { browser: docked } : {}),
    roomState: async () => ({ snapshot, active: [], approvals: [], questions: [], mounts: [] }),
    onRoomEvent: async (cb: any) => { listeners.add(cb); return () => listeners.delete(cb); } };
}`;
  },
};

async function inElectron() {
  const { app, BrowserWindow } = await import('electron');
  const { url, session: saved, words, profile } = JSON.parse(process.env.APEX_MEASURE);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  await app.whenReady();
  const win = new BrowserWindow({ width: 1900, height: 1000, enableLargerThanScreen: true, webPreferences: { contextIsolation: true, sandbox: true } });
  win.setContentSize(1900, 1000);
  const run = (code) => win.webContents.executeJavaScript(`(async()=>{${code}})()`);
  const debug = win.webContents.debugger;
  await win.loadURL(`${url}branding/mark.svg`);
  await run(`localStorage.clear();localStorage.setItem('apex-deck.demo.session.v1',${JSON.stringify(JSON.stringify(saved))})`);
  await win.loadURL(url);
  for (let i = 0; i < 200 && await run('return document.querySelectorAll(".message-row").length') < 180; i++) await sleep(50);
  await sleep(2500);
  debug.attach('1.3');
  await debug.sendCommand('Performance.enable');
  const metrics = async () => Object.fromEntries((await debug.sendCommand('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
  const cpu = () => app.getAppMetrics().find((m) => m.pid === win.webContents.getOSProcessId()).cpu.cumulativeCPUUsage;
  const rows = {};
  const measure = async (name) => {
    await sleep(700);
    const [m0, c0, t0] = [await metrics(), cpu(), performance.now()];
    await sleep(6000);
    const [m1, c1, seconds] = [await metrics(), cpu(), (performance.now() - t0) / 1000];
    const share = (key) => `${((m1[key] - m0[key]) / seconds * 100).toFixed(1)}%`;
    rows[name] = { 'window CPU': `${((c1 - c0) / seconds * 100).toFixed(1)}%`, 'main thread': share('TaskDuration'), script: share('ScriptDuration'), layout: share('LayoutDuration'), style: share('RecalcStyleDuration') };
    if (!profile || name === 'idle') return;
    await debug.sendCommand('Profiler.enable');
    await debug.sendCommand('Profiler.start');
    await sleep(4000);
    const { profile: { nodes, samples, timeDeltas, startTime, endTime } } = await debug.sendCommand('Profiler.stop');
    const byId = new Map(nodes.map((node) => [node.id, node])), parent = new Map(nodes.flatMap((node) => (node.children ?? []).map((child) => [child, node.id])));
    const total = new Map();
    samples.forEach((id, i) => {
      const names = new Set();
      for (let at = id; at !== undefined; at = parent.get(at)) names.add(byId.get(at).callFrame.functionName);
      for (const fn of names) if (fn) total.set(fn, (total.get(fn) ?? 0) + timeDeltas[i]);
    });
    console.log(`\n${name}: time in each function and what it calls`);
    for (const [fn, time] of [...total].sort((a, b) => b[1] - a[1]).slice(0, 25)) console.log(`  ${(time / (endTime - startTime) * 100).toFixed(1).padStart(5)}%  ${fn}`);
  };
  const refresh = await run('let n=0,on=true;const count=()=>{n++;if(on)requestAnimationFrame(count)};requestAnimationFrame(count);await new Promise(r=>setTimeout(r,2000));on=false;return Math.round(n/2)');
  await measure('idle');
  const step = (i) => ({ type: 'work_step', id: 'bot', step: { key: `s${i}`, parent: null, kind: 'command', label: `Read file ${i}.ts`, detail: `cat ${i}.ts`, folder: null, output: i < 11 ? 'ok' : null, exit_code: i < 11 ? 0 : null, duration_ms: i < 11 ? 300 : null, status: i < 11 ? 'done' : 'running' } });
  await run(`window.rooms=${JSON.stringify(saved.panes.filter((pane) => pane.kind === 'chat').map((pane) => pane.id))};for(const event of ${JSON.stringify([{ type: 'turn_started', id: 'bot' }, ...Array.from({ length: 12 }, (_, i) => step(i))])})rooms.forEach(room=>emit(room,event))`);
  await sleep(1500);
  if (await run('return document.querySelectorAll(".working-line").length') !== 3) throw new Error('three chats should be at work');
  if (saved.panes.length > 3 && await run('return document.querySelector(".browser-place")?.getBoundingClientRect().width ?? 0') < 1) throw new Error('the Preview should be docked');
  await measure('working');
  await run(`const words=${JSON.stringify(words)};let seq=1000;rooms.forEach((room,n)=>{let at=n*200;setInterval(()=>{
    if(at<words.length){emit(room,{type:'delta',id:'bot',text:words.slice(at,at+=16)});return;}
    at=0;emit(room,{type:'message_added',message:{seq:seq++,speaker:{kind:'bot',id:'bot'},text:words,at:Date.now()}});emit(room,{type:'turn_started',id:'bot'});
  },40)})`);
  await measure('streaming');
  console.log(`\nThree chats${saved.panes.length > 3 ? ' and a docked Preview' : ''}, display at ${refresh} frames a second`);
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
    // Names survive so a profile can be read; the code is otherwise a release's.
    await build({ logLevel: 'error', plugins: [pretendHost], build: { outDir: path.join(temp, 'dist'), emptyOutDir: true, minify: false } });
    server = await preview({ logLevel: 'error', build: { outDir: path.join(temp, 'dist') }, preview: { port: 0, host: 'localhost' } });
    const env = { ...process.env, APEX_MEASURE: JSON.stringify({ url: `http://localhost:${server.httpServer.address().port}/`, session, words: `${reply(1)}\n\n${reply(2)}`, profile: process.argv.includes('--profile') }) };
    delete env.ELECTRON_RUN_AS_NODE;
    const child = spawn(electron, [fileURLToPath(import.meta.url), '--force-prefers-no-reduced-motion', `--user-data-dir=${path.join(temp, 'profile')}`], { stdio: 'inherit', env });
    process.exitCode = await new Promise((resolve) => child.on('exit', (code) => resolve(code ?? 1)));
  } finally {
    await server?.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}

// Not awaited: Electron only becomes ready once this file has finished loading.
(process.versions.electron ? inElectron() : main()).catch(async (error) => {
  console.error(error);
  process.exitCode = 1;
  if (process.versions.electron) (await import('electron')).app.exit(1);
});
