import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { runInNewContext } from 'node:vm';
import { inflateSync } from 'node:zlib';
import { BADGE_PICTURES, createBadge } from '../desktop/badge.mjs';

const nativeImage = { createFromDataURL: (url) => ({ url, isEmpty: () => false }) };
const pictureUrl = (index) => `data:image/png;base64,${BADGE_PICTURES[index]}`;

function fakeWindow(id) {
  const loads = [];
  const win = {
    id, overlays: [], destroyed: false,
    isDestroyed: () => win.destroyed,
    setOverlayIcon: (image, description) => win.overlays.push([image?.url ?? null, description]),
    webContents: { on: (name, run) => { if (name === 'did-finish-load') loads.push(run); } },
    load: () => loads.forEach((run) => run()),
  };
  return win;
}

function setup({ platform = 'win32', images = nativeImage } = {}) {
  const counts = [];
  const windows = new Map();
  const popouts = new Map();
  const badge = createBadge({ app: { setBadgeCount: (n) => counts.push(n) }, nativeImage: images, windows, popouts: () => popouts.values(), platform });
  const add = (map, id, count) => {
    const win = fakeWindow(id);
    map.set(id, { win, badge: count });
    return win;
  };
  return { badge, counts, windows, popouts, add };
}

test('Windows draws 1 to 9, then 9+, says the exact number, and clears at zero', () => {
  const { badge, counts, windows, add } = setup();
  const win = add(windows, 1, 0);
  for (const [count, index, words] of [
    [1, 0, '1 item needs attention'], [2, 1, '2 items need attention'], [9, 8, '9 items need attention'],
    [10, 9, '10 items need attention'], [12, 9, '12 items need attention'],
  ]) {
    windows.get(1).badge = count;
    badge.update();
    assert.deepEqual(win.overlays.at(-1), [pictureUrl(index), words]);
  }
  windows.get(1).badge = 0;
  badge.update();
  assert.deepEqual(win.overlays.at(-1), [null, '']);
  assert.deepEqual(counts, []);
});

test('every open window, pop-outs included, shows the total of the Deck windows', () => {
  const { badge, windows, popouts, add } = setup();
  const wins = [add(windows, 1, 2), add(windows, 2, 3), add(popouts, 3, undefined)];
  badge.update();
  for (const win of wins) assert.deepEqual(win.overlays, [[pictureUrl(4), '5 items need attention']]);
});

test('a new window is badged at once and again when its page loads', () => {
  const { badge, windows, popouts, add } = setup();
  add(windows, 1, 4);
  const popout = add(popouts, 2, undefined);
  badge.attach(popout);
  assert.equal(popout.overlays.length, 1);
  windows.get(1).badge = 6;
  popout.load();
  assert.deepEqual(popout.overlays.at(-1), [pictureUrl(5), '6 items need attention']);
});

test('a closed or failing window does not stop the others', (t) => {
  t.mock.method(console, 'warn', () => {});
  const { badge, windows, add } = setup();
  const gone = add(windows, 1, 1);
  gone.destroyed = true;
  add(windows, 2, 0).setOverlayIcon = () => { throw new Error('no taskbar'); };
  const last = add(windows, 3, 0);
  badge.update();
  assert.deepEqual(gone.overlays, []);
  assert.equal(last.overlays.length, 1);
});

test('a picture that fails clears the old badge', (t) => {
  t.mock.method(console, 'warn', () => {});
  for (const createFromDataURL of [() => { throw new Error('bad'); }, () => ({ isEmpty: () => true })]) {
    const { badge, windows, add } = setup({ images: { createFromDataURL } });
    const win = add(windows, 1, 3);
    badge.update();
    assert.deepEqual(win.overlays, [[null, '']]);
  }
});

test('macOS and Linux keep the system count and get no overlay', () => {
  for (const platform of ['darwin', 'linux']) {
    const { badge, counts, windows, popouts, add } = setup({ platform });
    const wins = [add(windows, 1, 2), add(windows, 2, 10), add(popouts, 3, undefined)];
    badge.update();
    badge.attach(wins[2]);
    wins[2].load();
    windows.delete(2);
    badge.update();
    assert.deepEqual(counts, [12, 2]);
    assert.deepEqual(wins.flatMap((win) => win.overlays), []);
  }
});

test('main.mjs badges a changed count and lowers it when one of two windows closes', async () => {
  const source = fs.readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  const between = (pattern) => {
    const found = source.match(pattern)?.[0];
    assert.ok(found, String(pattern));
    return found;
  };
  const { badge, windows, add } = setup();
  const first = add(windows, 1, 0);
  add(windows, 2, 0);
  let setBadge, closed;
  runInNewContext(between(/handle\('shell:setBadge',[\s\S]*?\n\}\);/), { badge, handle: (_, run) => { setBadge = run; } });
  await setBadge(windows.get(1), 2);
  await setBadge(windows.get(2), 5);
  assert.deepEqual(first.overlays.at(-1), [pictureUrl(6), '7 items need attention']);
  runInNewContext(between(/win\.on\('closed', \(\) => \{\n    browser\.closeAll\(\);\n    closePopoutsOf[\s\S]*?\n  \}\);/), {
    win: { id: 2, on: (_, run) => { closed = run; } }, browser: { closeAll() {} }, closePopoutsOf() {},
    windows, badge, gate: { confirmed: false }, Menu: { setApplicationMenu() {} }, menu: () => null,
  });
  closed();
  assert.deepEqual(first.overlays.at(-1), [pictureUrl(1), '2 items need attention']);
});

test('the stored pictures are ten different 32x32 PNGs', () => {
  assert.equal(new Set(BADGE_PICTURES).size, 10);
  for (const picture of BADGE_PICTURES) {
    const png = Buffer.from(picture, 'base64');
    assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [32, 32]);
    // Eight-bit RGBA: one filter byte and 128 bytes a row.
    const data = png.subarray(41, 41 + png.readUInt32BE(33));
    assert.equal(inflateSync(data).length, 32 * 129);
  }
});
