// DIAGNOSTIC (temporary): start cold Vite servers over and over, `workers` at a
// time, for `minutes`. Any run past 40 s is killed and its whole log printed.
import { spawn } from 'node:child_process';
import path from 'node:path';
const [minutes = '20', workers = '3'] = process.argv.slice(2);
const end = Date.now() + Number(minutes) * 60000;
const one = path.join(import.meta.dirname, 'vite-one.mjs');
let runs = 0, stalls = 0, failures = 0;
async function worker(w) {
  while (Date.now() < end) {
    const mode = ['index', 'inline', 'electron'][runs % 3];
    const n = ++runs;
    const child = spawn(process.execPath, [one, mode], { env: { ...process.env, DEBUG: 'vite:deps' }, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    child.stdout.on('data', (b) => out += b); child.stderr.on('data', (b) => out += b);
    const started = Date.now();
    const code = await new Promise((resolve) => {
      const timer = setTimeout(() => { stalls++; console.log(`\n===== STALL run ${n} (${mode}, worker ${w}) still going =====\n${out}\n===== end of stall ${n} =====`); child.kill('SIGKILL'); }, mode === 'electron' ? 150000 : 40000);
      child.on('exit', (c) => { clearTimeout(timer); resolve(c); });
    });
    const secs = ((Date.now() - started) / 1000).toFixed(1);
    if (code !== 0 && code !== null) { failures++; console.log(`\n===== FAILED run ${n} (${mode}) exit ${code} =====\n${out}`); }
    else if (code === 0) console.log(`run ${n} ${mode} ok in ${secs}s`);
  }
}
await Promise.all(Array.from({ length: Number(workers) }, (_, w) => worker(w)));
console.log(`\nSUMMARY runs=${runs} stalls=${stalls} failures=${failures}`);
process.exit(stalls || failures ? 1 : 0);
