// tests/design-canvas.test.mjs
// Reading a design folder. The canvas renderer only draws what these return, so
// a design that cannot be drawn should be a message, never a crash or a blank
// panel with no explanation.
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  artboardPath,
  artboardsOnPage,
  canvasBounds,
  designFolder,
  fitZoom,
  parseCanvas,
  resolveArtboardLink,
  ZOOM_MAX,
  ZOOM_MIN,
  wheelZoom,
} from '../src/designCanvas.ts';

const draft = JSON.stringify({
  version: 1,
  name: 'Draft',
  pages: [{ id: 'draft', name: 'Draft' }],
  artboards: [
    { id: 'room', file: 'Draft.dc.html', page: 'draft', x: 0, y: 0, w: 1280, h: 800, is_interactive: true },
    { id: 'empty', file: 'Draft-empty.dc.html', page: 'draft', x: 1360, y: 0, w: 460, h: 640 },
  ],
});

test('the shape Deck writes is the shape the panel reads', () => {
  const canvas = parseCanvas(draft);
  assert.equal(canvas.name, 'Draft');
  assert.deepEqual(canvas.problems, []);
  assert.deepEqual(canvas.pages, [{ id: 'draft', name: 'Draft' }]);
  const boards = artboardsOnPage(canvas, 'draft');
  assert.equal(boards.length, 2);
  assert.deepEqual(boards[0], { id: 'room', file: 'Draft.dc.html', page: 'draft', x: 0, y: 0, w: 1280, h: 800, interactive: true });
  assert.equal(boards[1].interactive, false, 'a board is only interactive when it says so');
});

test('broken JSON is a message, not an exception', () => {
  const canvas = parseCanvas('{"name": "Draft", ');
  assert.equal(canvas.artboards.length, 0);
  assert.match(canvas.problems[0], /not valid JSON/);
});

test('a board with no file is reported and skipped, and the rest still load', () => {
  const canvas = parseCanvas(JSON.stringify({
    artboards: [{ id: 'a', w: 100, h: 100 }, { id: 'b', file: 'B.dc.html' }],
  }));
  assert.equal(canvas.artboards.length, 1);
  assert.equal(canvas.artboards[0].file, 'B.dc.html');
  assert.match(canvas.problems.join(' '), /Artboard 1 has no file/);
});

test('duplicate ids are reported instead of drawing two boards on top of each other', () => {
  const canvas = parseCanvas(JSON.stringify({
    artboards: [{ id: 'a', file: 'A.dc.html' }, { id: 'a', file: 'B.dc.html' }],
  }));
  assert.equal(canvas.artboards.length, 1);
  assert.match(canvas.problems.join(' '), /both called "a"/);
});

test('a design with no pages still gets one, and boards land on it', () => {
  const canvas = parseCanvas(JSON.stringify({ artboards: [{ id: 'a', file: 'A.dc.html' }] }));
  assert.deepEqual(canvas.pages, [{ id: 'default', name: 'Canvas' }]);
  assert.equal(canvas.artboards[0].page, 'default');
});

test('pages named only by boards are discovered', () => {
  const canvas = parseCanvas(JSON.stringify({
    artboards: [{ id: 'a', file: 'A.dc.html', page: 'phone' }, { id: 'b', file: 'B.dc.html', page: 'desk' }],
  }));
  assert.deepEqual(canvas.pages.map((p) => p.id), ['phone', 'desk']);
});

test('impossible sizes are clamped rather than hiding the artboard', () => {
  const canvas = parseCanvas(JSON.stringify({ artboards: [{ id: 'a', file: 'A.dc.html', w: 99999, h: 0 }] }));
  assert.equal(canvas.artboards[0].w, 8000);
  assert.equal(canvas.artboards[0].h, 1);
});

test('bounds cover every board including the gutter between them', () => {
  const canvas = parseCanvas(draft);
  assert.deepEqual(canvasBounds(canvas.artboards), { x: 0, y: 0, w: 1820, h: 800 });
});

test('an empty page has finite bounds and a usable zoom', () => {
  const bounds = canvasBounds([]);
  assert.equal(bounds.w, 1);
  assert.ok(Number.isFinite(fitZoom(bounds, { w: 400, h: 300 })));
});

test('fit never enlarges past 1:1 and never falls below the floor', () => {
  const small = canvasBounds([{ id: 'a', file: 'A', page: 'p', x: 0, y: 0, w: 100, h: 100, interactive: false }]);
  assert.equal(fitZoom(small, { w: 900, h: 900 }), 1);
  const huge = canvasBounds([{ id: 'a', file: 'A', page: 'p', x: 0, y: 0, w: 40000, h: 40000, interactive: false }]);
  assert.equal(fitZoom(huge, { w: 400, h: 300 }), ZOOM_MIN);
  assert.ok(fitZoom(small, { w: 0, h: 0 }) > 0);
  assert.ok(ZOOM_MAX > ZOOM_MIN);
});

test('a canvas path and its artboards resolve inside the same folder', () => {
  assert.equal(designFolder('design/Draft/canvas.json'), 'design/Draft');
  assert.equal(designFolder('design/Draft/'), 'design/Draft');
  assert.equal(artboardPath('design/Draft', 'Draft.dc.html'), 'design/Draft/Draft.dc.html');
  assert.equal(artboardPath('C:\\work\\Draft', 'Draft.dc.html'), 'C:\\work\\Draft\\Draft.dc.html');
  assert.equal(artboardPath('', 'Draft.dc.html'), 'Draft.dc.html');
});

test('prototype links resolve from their board and stay inside the design', () => {
  const from = 'mobile/home.dc.html';
  assert.equal(resolveArtboardLink(from, 'detail.dc.html'), 'mobile/detail.dc.html');
  assert.equal(resolveArtboardLink(from, '../desktop/detail.dc.html'), 'desktop/detail.dc.html');
  for (const href of ['../../outside.dc.html', '/root.dc.html', 'https://outside/detail.dc.html']) {
    assert.equal(resolveArtboardLink(from, href), null);
  }
});

test('wheelZoom steps smoothly for pinch, caps mouse notches, and stays in range', () => {
  assert.ok(Math.abs(wheelZoom(1, -4) - Math.exp(0.04)) < 1e-9);
  assert.equal(wheelZoom(1, 100), wheelZoom(1, 30));
  assert.ok(wheelZoom(1, -30) > 1 && wheelZoom(1, 30) < 1);
  assert.equal(wheelZoom(ZOOM_MAX, -30), ZOOM_MAX);
  assert.equal(wheelZoom(ZOOM_MIN, 30), ZOOM_MIN);
  assert.equal(wheelZoom(0.5, Number.NaN), 0.5);
});
