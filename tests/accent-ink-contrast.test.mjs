import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

const SRC = new URL('../src/', import.meta.url);

// Dark themes use a pale --accent, so anything drawn on it must use --accent-ink, not white.
test('no rule puts white text on an accent background', () => {
  const bad = [];
  for (const file of readdirSync(SRC, { recursive: true }).filter(name => name.endsWith('.css'))) {
    const css = readFileSync(new URL(file.replaceAll('\\', '/'), SRC), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
    for (const [, selector, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const onAccent = /(^|;)\s*background(-color)?\s*:\s*var\(--accent\b/.test(body);
      const white = /(^|;)\s*color\s*:\s*(#fff(fff)?|white)\b/i.test(body);
      if (onAccent && white) bad.push(`${file}: ${selector.trim()}`);
    }
  }
  assert.deepEqual(bad, []);
});
