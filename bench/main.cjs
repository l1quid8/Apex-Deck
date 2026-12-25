const { app, BrowserWindow, contentTracing } = require('electron');
const fs = require('node:fs'), path = require('node:path');
const [url, sessionJson, out, tag] = process.env.BENCH.split('\n');
const SECONDS = 6;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
app.commandLine.appendSwitch('force-prefers-no-reduced-motion');
app.whenReady().then(async () => {
  const win = new BrowserWindow({ show: true, width: 1900, height: 1000, enableLargerThanScreen: true, webPreferences: { contextIsolation: true, sandbox: true, backgroundThrottling: false } });
  win.setContentSize(1900, 1000);
  win.webContents.on('console-message', (e) => { if (e.level === 'error') console.log('[page]', e.message); });
  const run = (code) => win.webContents.executeJavaScript(code);
  const dbg = win.webContents.debugger;
  try {
    await win.loadURL(url + 'branding/mark.svg').catch(() => {});
    await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",' + JSON.stringify(sessionJson) + ')');
    dbg.attach('1.3');
    await dbg.sendCommand('Performance.enable');
    await dbg.sendCommand('Page.enable');
    await dbg.sendCommand('Page.addScriptToEvaluateOnNewDocument', { source: `
      window.off = {};
      const set = CSSStyleDeclaration.prototype.setProperty;
      CSSStyleDeclaration.prototype.setProperty = function (k, ...r) { if (k === '--lc-ink' && window.off.ink) return; return set.call(this, k, ...r); };
      const raf = window.requestAnimationFrame.bind(window); const held = [];
      window.requestAnimationFrame = (cb) => { if (window.off.raf) { held.push(cb); return 0; } return raf(cb); };
      window.rafOn = () => { window.off.raf = false; held.splice(0).forEach((cb) => raf(cb)); };
      window.frames = 0; const count = () => { window.frames++; if (window.counting) raf(count); }; window.countFrames = (on) => { if (on && !window.counting) { window.counting = true; raf(count); } if (!on) window.counting = false; };
      window.css = (text) => { let s = document.getElementById('bench-css'); if (!s) { s = document.createElement('style'); s.id = 'bench-css'; document.head.append(s); } s.textContent = text; };
    ` });
    await win.loadURL(url);
    for (let i = 0; i < 200 && (await run('document.querySelectorAll(".message-row").length')) < 3; i++) await sleep(50);
    await sleep(2500);
    const metrics = async () => Object.fromEntries((await dbg.sendCommand('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    const cpu = () => Object.fromEntries(app.getAppMetrics().filter((m) => m.type === 'Tab' || m.type === 'GPU').map((m) => [m.type, m.cpu.cumulativeCPUUsage ?? 0]));
    const results = {};
    const measure = async (name, { profile = false } = {}) => {
      await sleep(700);
      const m0 = await metrics(), c0 = cpu(), t0 = performance.now();
      await sleep(SECONDS * 1000);
      const m1 = await metrics(), c1 = cpu(), s = (performance.now() - t0) / 1000;
      const per = (k) => +(((m1[k] - m0[k]) / s) * 100).toFixed(1), n = (k) => Math.round((m1[k] - m0[k]) / s);
      results[name] = { rendererCpu: +(((c1.Tab - c0.Tab) / s) * 100).toFixed(1), gpuCpu: +(((c1.GPU - c0.GPU) / s) * 100).toFixed(1), mainThread: per('TaskDuration'), script: per('ScriptDuration'), style: per('RecalcStyleDuration'), layout: per('LayoutDuration'), stylesPerSec: n('RecalcStyleCount'), layoutsPerSec: n('LayoutCount') };
      if (profile) {
        await dbg.sendCommand('Profiler.enable'); await dbg.sendCommand('Profiler.setSamplingInterval', { interval: 500 }); await dbg.sendCommand('Profiler.start');
        await sleep(4000);
        const { profile: p } = await dbg.sendCommand('Profiler.stop'); await dbg.sendCommand('Profiler.disable');
        const self = new Map(), byId = new Map(p.nodes.map((x) => [x.id, x])); const total = p.endTime - p.startTime;
        p.samples.forEach((id, i) => { const f = byId.get(id).callFrame; const k = (f.functionName || '(anon)') + ' ' + f.url.split('/').pop() + ':' + f.lineNumber; self.set(k, (self.get(k) ?? 0) + p.timeDeltas[i]); });
        const parent = new Map(); for (const x of p.nodes) for (const c of x.children ?? []) parent.set(c, x.id);
        const incl = new Map(); p.samples.forEach((id, i) => { const seen = new Set(); for (let at = id; at !== undefined; at = parent.get(at)) { const f = byId.get(at).callFrame; if (f.functionName) seen.add(f.functionName + ' ' + f.url.split('/').pop() + ':' + f.lineNumber); } for (const k of seen) incl.set(k, (incl.get(k) ?? 0) + p.timeDeltas[i]); });
        results[name].inclusive = [...incl].sort((a, b) => b[1] - a[1]).slice(0, 45).map(([k, v]) => ((v / total) * 100).toFixed(1) + '% ' + k);
        results[name].top = [...self].sort((a, b) => b[1] - a[1]).slice(0, 14).map(([k, v]) => ((v / total) * 100).toFixed(1) + '% ' + k);
      }
      const { top, inclusive, ...rest } = results[name]; console.log(tag, '|', name, JSON.stringify(rest)); if (top) console.log('  self:', top.join('\n        ')); if (inclusive) console.log('  inclusive:', inclusive.join('\n        '));
    };
    const trace = async (name) => {
      await contentTracing.startRecording({ included_categories: ['devtools.timeline', 'disabled-by-default-devtools.timeline', 'cc', 'blink', 'blink.animations', 'viz'] });
      await sleep(3000);
      const file = await contentTracing.stopRecording(path.join(out, tag + '-' + name + '.trace.json'));
      const { traceEvents } = JSON.parse(fs.readFileSync(file, 'utf8'));
      const names = new Map(); for (const e of traceEvents) if (e.ph === 'M' && e.name === 'thread_name') names.set(e.pid + ':' + e.tid, e.args.name);
      const renderer = win.webContents.getOSProcessId(); const sum = new Map();
      for (const e of traceEvents) if (e.ph === 'X' && e.pid === renderer) { const k = (names.get(e.pid + ':' + e.tid) ?? '?') + ' | ' + e.name; const s = sum.get(k) ?? [0, 0]; s[0] += e.dur ?? 0; s[1]++; sum.set(k, s); }
      console.log('TRACE', name);
      const why = new Map(); for (const e of traceEvents) if (e.name === 'Animation' && e.args?.data) { const d = e.args.data; const k = JSON.stringify({ n: d.displayName ?? d.name, state: d.state, failed: d.compositeFailed, un: d.unsupportedProperties }); why.set(k, (why.get(k) ?? 0) + 1); }
      for (const [k, n] of why) console.log('    ANIM x' + n, k); for (const [k, [d, n]] of [...sum].sort((a, b) => b[1][0] - a[1][0]).slice(0, 34)) console.log('   ', (d / 30000).toFixed(1) + '%', 'x' + n, k);
      fs.rmSync(file, { force: true });
    };
    await run('countFrames(true)'); const f0 = await run('window.frames'); await sleep(2000); console.log('screen refresh', ((await run('window.frames')) - f0) / 2); await run('countFrames(false)');
    await measure('idle');
    await run(`['a','b','c'].forEach((r) => { emitRoom(r, { type: 'turn_started', id: 'bot' });
      for (let i = 0; i < 12; i++) emitRoom(r, { type: 'work_step', id: 'bot', step: { key: 's' + i, parent: null, kind: 'command', label: 'Read file ' + i + '.ts', detail: 'cat file' + i, folder: null, output: i < 11 ? 'ok' : null, exit_code: i < 11 ? 0 : null, duration_ms: i < 11 ? 300 : null, status: i < 11 ? 'done' : 'running' } }); })`);
    await sleep(1500);
    console.log('working lines', await run('document.querySelectorAll(".working-line .thinking-glyph").length'), 'rows', await run('document.querySelectorAll(".message-row").length'));
    console.log('animations', JSON.stringify(await run('Object.entries(document.getAnimations().reduce((o,a)=>{const k=(a.animationName||"js")+" "+a.effect.target.className;o[k]=(o[k]||0)+1;return o},{}))')));
    fs.writeFileSync(path.join(out, tag + '-busy.png'), (await win.webContents.capturePage()).toPNG());
    await measure('busy', { profile: true });
    await run('css(".thinking-glyph{display:none!important}")'); await run('css("")'); await trace('busy');
    await run('css(".lc-phrase,.lc-shine *,.lc-shine *::before,.identicon i{animation:none!important}");off.raf=true'); await measure('everything still', { profile: true }); await run('css("");rafOn()');
    await run('css(".identicon i{animation:none!important}")'); await measure('busy, no avatar wave'); await run('css("")');
    // Real replies: about 25 pieces of text a second, a new message after each, the way an agent streams.
    await run(`window.reply = ${JSON.stringify(process.env.REPLY)}; window.seq = 1000; window.streams = ['a','b','c'].map((r, n) => { let at = n * 200; return setInterval(() => {
      if (at >= reply.length) { at = 0; emitRoom(r, { type: 'message_added', message: { seq: seq++, speaker: { kind: 'bot', id: 'bot' }, text: reply, at: Date.now() } }); emitRoom(r, { type: 'turn_started', id: 'bot' }); return; }
      emitRoom(r, { type: 'delta', id: 'bot', text: reply.slice(at, at + 16) }); at += 16; }, 40); }); 0`);
    await measure('streaming 25/s per chat', { profile: true }); await trace('streaming');
    await run('streams.forEach(clearInterval);0'); await sleep(300);
    fs.writeFileSync(path.join(out, tag + '.json'), JSON.stringify(results, null, 1));
    app.exit(0);
  } catch (error) { console.error(error); app.exit(1); }
});
