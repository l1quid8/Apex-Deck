import test from 'node:test';
import assert from 'node:assert/strict';
import {
  COMPANION_PHRASES,
  CompanionDirector,
  PHRASE_MAX_MS,
  PHRASE_MEMORY,
  PHRASE_MIN_MS,
  createCompanionRng,
  seededRng,
} from '../src/liveCompanionEngine.ts';
import { companionModeFor, companionStatusFor } from '../src/liveCompanionState.ts';

const director = (seed = 12345) => new CompanionDirector(seededRng(seed));

test('simultaneous agents get independent per-instance randomness', () => {
  const realNow = Date.now;
  Date.now = () => 1_777_777_777_000; // Freeze wall-clock to the exact same millisecond.
  try {
    const signatures = new Set();
    for (let i = 0; i < 20; i++) {
      const draw = new CompanionDirector(createCompanionRng());
      signatures.add([draw.nextPhrase(), draw.nextPhraseDelay(), draw.nextPhrase(), draw.nextPhraseDelay()].join('|'));
    }
    assert.equal(signatures.size, 20, 'all 20 simultaneously mounted agents receive independent sequences');
  } finally {
    Date.now = realNow;
  }
});

test('the opening phrase is randomized, and phrases avoid the last 8', () => {
  const openings = new Set();
  for (let seed = 1; seed <= 80; seed++) openings.add(director(seed).nextPhrase());
  assert.ok(openings.size >= 12, `opening phrase randomized (${openings.size}/24)`);

  const draw = director(99);
  const recent = [];
  for (let i = 0; i < 500; i++) {
    const phrase = draw.nextPhrase();
    assert.ok(!recent.includes(phrase), `phrase "${phrase}" repeated within last ${PHRASE_MEMORY}`);
    assert.ok(COMPANION_PHRASES.includes(phrase));
    recent.push(phrase);
    if (recent.length > PHRASE_MEMORY) recent.shift();
  }
});

test('a phrase stays for 5 to 8 seconds', () => {
  const draw = director(7);
  const delays = Array.from({ length: 1000 }, () => draw.nextPhraseDelay());
  assert.ok(delays.every((ms) => ms >= PHRASE_MIN_MS && ms <= PHRASE_MAX_MS));
  assert.deepEqual([PHRASE_MIN_MS, PHRASE_MAX_MS], [5000, 8000]);
  assert.ok(new Set(delays).size > 500, 'the cadence varies');
});

test('state precedence and truthful labels never shadow Waiting, Quiet, Writing, or Planning', () => {
  const base = { running: true, quiet: false, asking: false, curating: false, planning: false, writing: false, toolOutsideWindow: false };
  const labels = { quiet: 'Quiet for 2m', curatingText: 'Curating context', toolText: 'Reading package.json', phaseText: 'Writing' };

  assert.equal(companionModeFor({ ...base, running: false }), null);
  assert.equal(companionModeFor({ ...base, quiet: true }), null);
  assert.equal(companionStatusFor({ ...base, quiet: true }, labels), 'Quiet for 2m');
  assert.equal(companionModeFor({ ...base, asking: true, writing: true, planning: true, toolOutsideWindow: true }), 'waiting');
  assert.equal(companionStatusFor({ ...base, asking: true, writing: true, planning: true, toolOutsideWindow: true }, labels), 'Waiting for you');
  assert.equal(companionModeFor({ ...base, curating: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, curating: true }, labels), 'Curating context');
  // Writing and Planning must keep their own truthful labels even if a toolText exists.
  assert.equal(companionModeFor({ ...base, writing: true, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, writing: true, toolOutsideWindow: true }, labels), 'Writing');
  assert.equal(companionModeFor({ ...base, planning: true, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, planning: true, toolOutsideWindow: true }, labels), 'Planning');
  assert.equal(companionModeFor({ ...base, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, toolOutsideWindow: true }, labels), 'Reading package.json');
  assert.equal(companionModeFor(base), 'full');
});

test('live steps bias the thread batch, with no repeats or raw activity reflected', () => {
  const d = director();
  const phrases = ['Hunting pixels…', 'Tracing toolbar edges…', 'Negotiating margins…'];
  assert.equal(d.nextPhrase(phrases, 'Toolbar styles'), phrases[1]);
  const seen = [phrases[1]];
  for (let i = 1; i < 100; i++) {
    const line = d.nextPhrase(phrases, 'Toolbar styles');
    assert.ok(!seen.slice(-PHRASE_MEMORY).includes(line));
    assert.ok(phrases.includes(line) || COMPANION_PHRASES.includes(line));
    seen.push(line);
  }
  assert.deepEqual(new Set(seen.slice(0, 3)), new Set(phrases));
  const full = Array.from({length: 10}, (_, i) => 'Phrase ' + i);
  for (let i = 0; i < 100; i++) assert.ok(full.includes(d.nextPhrase(full)));
  for (const batch of [undefined, full]) {
    const live = d.nextPhrase(batch, 'Running npm test /untrusted-path');
    assert.match(live, /edge cases|tests|cracks/);
    assert.doesNotMatch(live, /untrusted/);
  }
});
