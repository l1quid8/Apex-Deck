import test from 'node:test';
import assert from 'node:assert/strict';
import { parseBlocks, sameBlock } from '../src/markdownText.ts';
import { createLiveText, TEXT_REST_MS } from '../src/liveText.ts';
import { GLYPH_REST_MS, onGlyphFrame } from '../src/glyphClock.ts';

const REPLY = '## Plan\n\nFirst **this**.\n\n- one\n- two\n\n1. a\n2. b\n\n> quoted\n\n---\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```ts\nrun();\n```';

test('a reply parsed again has the same blocks, and any change shows', () => {
  const once = parseBlocks(REPLY), twice = parseBlocks(REPLY);
  assert.equal(new Set(once.map((block) => block.kind)).size, 7, 'every kind of block is here');
  once.forEach((block, i) => assert.ok(sameBlock(block, twice[i]), block.kind));
  const changes = [['## Plan', '# Plan'], ['Plan', 'Plans'], ['this', 'that'], ['- two', '- two!'], ['- two', '- two\n- three'], ['- two', '  - two'], ['2. b', '3. b'],
    ['quoted', 'quote'], ['| A |', '| C |'], ['| 1 |', '| 3 |'], ['| 1 | 2 |', '| 1 | 2 |\n| 3 | 4 |'], ['```ts', '```js'], ['run();', 'walk();']];
  for (const [from, to] of changes) {
    const other = parseBlocks(REPLY.replace(from, to));
    assert.ok(once.some((block, i) => !other[i] || !sameBlock(block, other[i])), `${from} to ${to}`);
  }
});

test('streamed words are held only while a reply is open, and handed over in order', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'] });
  const live = createLiveText();
  let told = 0;
  const off = live.subscribe(() => { told++; });
  assert.equal(live.add('a', 'x'), false, 'the first words go to the chat');
  live.open('a');
  t.mock.timers.tick(TEXT_REST_MS);
  assert.equal(live.add('a', 'one '), true);
  assert.equal(live.add('b', 'other'), false, 'another agent has to open its own');
  assert.equal(told, 1, 'the first held words show at once');
  for (let i = 0; i < 20; i++) live.add('a', `${i} `);
  assert.equal(told, 1, 'a burst waits');
  t.mock.timers.tick(TEXT_REST_MS);
  assert.equal(told, 2, 'and shows together');
  const held = live.held();
  assert.equal(live.held(), held, 'the same object until something changes');
  const words = `one ${Array.from({ length: 20 }, (_, i) => `${i} `).join('')}`;
  assert.deepEqual(live.take(), [['a', words]]);
  assert.equal(told, 3);
  assert.deepEqual(live.held(), {});
  assert.equal(live.add('a', 'later'), false, 'after another event the chat goes first again');
  assert.deepEqual(live.take(), []);
  assert.equal(told, 3, 'nothing to hand over, nothing to redraw');
  live.open('a'); live.add('a', 'gone'); live.clear();
  assert.deepEqual(live.take(), [], 'a replaced chat drops its words');
  const last = told;
  off(); live.open('a'); live.add('a', 'x'); t.mock.timers.tick(1000);
  assert.equal(told, last);
});

test('every particle shares one rested frame, and none runs once the last stops', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const frames = [];
  const saved = { raf: globalThis.requestAnimationFrame, caf: globalThis.cancelAnimationFrame };
  globalThis.requestAnimationFrame = (cb) => frames.push(cb);
  globalThis.cancelAnimationFrame = (id) => { frames[id - 1] = () => {}; };
  try {
    let a = 0, b = 0;
    const stopA = onGlyphFrame(() => { a++; }), stopB = onGlyphFrame(() => { b++; });
    assert.equal(frames.length, 0, 'no frame is asked for before the rest');
    for (let i = 1; i <= 5; i++) {
      t.mock.timers.tick(GLYPH_REST_MS);
      assert.equal(frames.length, i, 'one frame for both');
      frames[i - 1](i * 33);
    }
    assert.deepEqual([a, b], [5, 5]);
    stopA(); t.mock.timers.tick(GLYPH_REST_MS); frames[5](200);
    assert.deepEqual([a, b], [5, 6]);
    stopB(); t.mock.timers.tick(10 * GLYPH_REST_MS);
    assert.equal(frames.length, 6, 'the clock is off');
    onGlyphFrame(() => { a++; })();
    t.mock.timers.tick(10 * GLYPH_REST_MS);
    assert.equal(frames.length, 6);
  } finally {
    globalThis.requestAnimationFrame = saved.raf; globalThis.cancelAnimationFrame = saved.caf;
  }
});
