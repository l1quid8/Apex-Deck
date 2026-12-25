import fs from 'node:fs';
for (const at of [300, 900, 1500, 2100, 2700, 3200]) {
  const [a, b] = ['before', 'after'].map((t) => fs.readFileSync(`bench-out/${t}-look-${at}.bin`));
  let max = 0, sum = 0, over = 0, ink = 0; const bg = a.subarray(0, 4);
  for (let i = 0; i < a.length; i++) { if (i % 4 === 3) continue; const d = Math.abs(a[i] - b[i]); max = Math.max(max, d); sum += d; if (d > 12) over++; if (Math.abs(a[i] - bg[i % 4]) > 20) ink++; }
  console.log('LOOKDIFF', at + 'ms', 'size', a.length === b.length, 'max', max, 'mean', (sum / (a.length * .75)).toFixed(2), 'channels off by >12:', over, 'of', ink, 'inked');
}
