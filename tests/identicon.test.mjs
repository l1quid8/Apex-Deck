import test from 'node:test';
import assert from 'node:assert/strict';
import { identiconCells } from '../src/identicon.ts';

const ids = ['null', 'jigga', 'opus', 'reviewer', 'a', 'gpt-5', 'claude.code', 'x_1'];

test('a pattern is 10 by 10 cells and the same id always draws the same pattern', () => {
  for (const id of ids) {
    const cells = identiconCells(id);
    assert.equal(cells.length, 100);
    assert.deepEqual(identiconCells(id), cells);
  }
});

test('ApexDriver draws the same pictures', () => {
  // The same pictures are in AgentPickerTests.swift. Change both together.
  const drawn = {
    '': '1101001011 0000000000 1111111111 0011111100 1100110011 0011001100 0011111100 1011111101 1011111101 0011111100',
    a: '1100110011 1011001101 0011001100 1000000001 0001001000 1000000001 0110110110 0110110110 1010110101 0000000000',
    // The first draw lights only 26 squares. Both clients must retry the same way.
    'agent-32': '0000110000 0111111110 0111001110 0010000100 0100000010 0010110100 0010110100 1111111111 1011001101 0111001110',
    wiseup: '0010110100 1101001011 0010110100 0010000100 1011111101 0011111100 1000110001 0101001010 1101111011 0110000110',
    'café-\u{10437}': '0000110000 1111111111 1100110011 0001001000 1100000011 1110000111 0111111110 1111001111 0100110010 1011111101',
  };
  for (const [id, picture] of Object.entries(drawn)) {
    assert.equal(identiconCells(id).map((c) => +c.on).join(''), picture.replaceAll(' ', ''), id);
  }
});

test('patterns are mirrored left to right, so each half carries the whole identity', () => {
  for (const id of ids) {
    const cells = identiconCells(id);
    for (let row = 0; row < 10; row++) {
      for (let col = 0; col < 5; col++) assert.equal(cells[row * 10 + col].on, cells[row * 10 + 9 - col].on, `${id} row ${row} col ${col}`);
    }
  }
});

test('no pattern is nearly empty or nearly solid', () => {
  for (let i = 0; i < 500; i++) {
    const lit = identiconCells(`agent-${i}`).filter((c) => c.on).length;
    assert.ok(lit >= 28 && lit <= 72, `agent-${i} lights ${lit} cells`);
  }
});

test('different ids usually draw different patterns', () => {
  const seen = new Set(ids.map((id) => identiconCells(id).map((c) => (c.on ? 1 : 0)).join('')));
  assert.equal(seen.size, ids.length);
});

test('the working shimmer runs as a diagonal wave from the top left', () => {
  const cells = identiconCells('jigga');
  assert.equal(cells[0].wave, 0);
  assert.equal(cells[9].wave, 9);
  assert.equal(cells[99].wave, 18);
});

test('scramble frames are random mirrored faces, never empty or solid', async () => {
  const { scrambleFrames } = await import('../src/identicon.ts');
  const frames = scrambleFrames(4);
  assert.equal(frames.length, 4);
  for (const frame of frames) {
    assert.equal(frame.length, 100);
    for (let row = 0; row < 10; row++) {
      for (let col = 0; col < 5; col++) assert.equal(frame[row * 10 + col], frame[row * 10 + 9 - col], 'mirrored left to right');
    }
    const lit = frame.filter(Boolean).length;
    assert.ok(lit > 0 && lit < 100, 'a face, not a blank or a block');
  }
  for (const same of [0.1, 0.9]) {
    const lit = scrambleFrames(1, () => same)[0].filter(Boolean).length;
    assert.ok(lit > 0 && lit < 100, 'a blank or solid draw is broken up');
  }
  let n = 0;
  const fixed = () => [0.1, 0.9, 0.3, 0.7][n++ % 4];
  n = 0; const a = scrambleFrames(2, fixed);
  n = 0; const b = scrambleFrames(2, fixed);
  assert.deepEqual(a, b, 'the random source is injectable');
});
