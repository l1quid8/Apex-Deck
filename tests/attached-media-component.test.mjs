import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
import { guardHostWrites } from '../src/hostBackends.ts';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { AttachmentDeferred } from '../src/attachmentRead.ts';
import { mediaName, mediaType } from '../src/media/kinds.ts';
import { loadReason, mediaSize, playReason } from '../src/media/mediaText.ts';
import { claimPlayback, releasePlayback } from '../src/media/playback.ts';

// A tiny renderer: hooks keep their slots between renders, effects rerun when
// their inputs change, and unmount runs every cleanup. Enough to mount the real
// MediaView and its loader, with the DOM replaced by plain element objects.
function compile(file, flags = ['typescript', 'jsx']) {
  const source = fs.readFileSync(new URL(file, import.meta.url), 'utf8');
  return transform(source.replace(/^import [\s\S]*?;\n/gm, '').replace(/^export /gm, ''), { transforms: flags, jsxRuntime: 'classic' }).code;
}
const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }) };

function mount(item, props, { schedule = () => {} } = {}) {
  const slots = [];
  let index = 0;
  const effects = [];
  const rerender = () => {};
  const useState = (initial) => {
    const at = index++;
    if (!(at in slots)) slots[at] = { value: typeof initial === 'function' ? initial() : initial };
    const slot = slots[at];
    return [slot.value, (next) => { slot.value = typeof next === 'function' ? next(slot.value) : next; rerender(); }];
  };
  const useRef = (initial) => { const at = index++; return (slots[at] ??= { current: initial }); };
  const useEffect = (effect, deps) => {
    const at = index++;
    const had = slots[at];
    if (!had || !deps || deps.some((value, i) => !Object.is(value, had.deps[i]))) {
      had?.cleanup?.();
      slots[at] = { deps, cleanup: undefined, run: effect };
      effects.push(slots[at]);
    }
  };
  const useCallback = (fn) => fn;
  const useMemo = (fn) => fn();
  const useContext = () => null;
  const createContext = () => ({});
  const loader = new Function('React', 'useState', 'useEffect', 'useCallback', 'AttachmentDeferred', 'mediaType', `${compile('../src/media/useMediaUrl.ts', ['typescript'])}\nreturn { useMediaLoad };`)(React, useState, useEffect, useCallback, AttachmentDeferred, mediaType);
  const view = new Function('React', 'createContext', 'useContext', 'useEffect', 'useRef', 'useState', 'EmbedCard', 'mediaName', 'loadReason', 'mediaSize', 'playReason', 'claimPlayback', 'releasePlayback', 'useMediaLoad', `${compile('../src/media/MediaView.tsx')}\nreturn MediaView;`)(
    React, createContext, useContext, useEffect, useRef, useState, () => null, mediaName, loadReason, mediaSize, playReason, claimPlayback, releasePlayback, loader.useMediaLoad);
  const render = (updates = {}) => {
    Object.assign(props, updates);
    index = 0;
    effects.length = 0;
    const tree = view({ item, ...props });
    for (const effect of effects) effect.cleanup = effect.run();
    return tree;
  };
  return { render, unmount: () => slots.forEach((slot) => slot?.cleanup?.()) };
}
const settled = () => new Promise((resolve) => setImmediate(resolve));
const find = (node, test) => !node || typeof node !== 'object' ? null : test(node) ? node : node.children?.map((child) => find(child, test)).find(Boolean) ?? null;
const text = (node) => typeof node === 'object' && node ? (node.children ?? []).map(text).join('') : String(node ?? '');
const media = (tree) => find(tree, (node) => ['img', 'video', 'audio'].includes(node.type));

for (const [kind, extension, event, tag] of [['image', 'png', 'onLoad', 'img'], ['video', 'mp4', 'onLoadedMetadata', 'video'], ['audio', 'mp3', 'onLoadedMetadata', 'audio']]) {
  test(`${kind} keeps its displayed media URL usable through chat rerenders`, async () => {
    let reads = 0;
    const backend = guardHostWrites({ readAttachment: async () => { reads++; return new Uint8Array([1, 2, 3]).buffer; } }, hostConnectionStore('local', 'Mac'));
    const h = mount({ kind, path: `/attachments/shot.${extension}` }, { read: backend.readAttachment, onReveal() {} });
    let url;
    try {
      h.render();
      await settled();
      url = media(h.render()).props.src;
      assert.ok(url);
      for (let i = 0; i < 10; i++) {
        const element = media(h.render({ read: backend.readAttachment }));
        assert.equal(element.type, tag);
        assert.equal(element.props.src, url);
        assert.deepEqual([...new Uint8Array(await (await fetch(element.props.src)).arrayBuffer())], [1, 2, 3]);
        await settled();
      }
      assert.equal(reads, 1, 'chat updates must not reread the attachment');
    } finally { h.unmount(); }
    await assert.rejects(fetch(url), 'unmount still releases the media URL');
  });

  test(`${kind} settles the transcript after its displayed size becomes known`, async () => {
    // Sending settles before the file read finishes. Loading media later grows
    // scrollHeight without changing the transcript's observed clientHeight.
    const scroll = { scrollTop: 200, clientHeight: 400, scrollHeight: 600 };
    let finishRead;
    const h = mount({ kind, path: `/attachments/shot.${extension}` }, {
      read: () => new Promise((resolve) => { finishRead = resolve; }),
      onReveal() {},
      onLoad: () => { scroll.scrollTop = scroll.scrollHeight - scroll.clientHeight; },
    });
    try {
      assert.equal(media(h.render()), null, 'nothing is drawn until the file is read');
      finishRead(new Uint8Array([1, 2, 3]).buffer);
      await settled();
      const element = media(h.render());
      scroll.scrollHeight = 920;
      element.props[event]?.();
      assert.equal(scroll.scrollTop, 520, 'the latest message stays visible after media loads');
    } finally { h.unmount(); }
  });
}

test('a big song waits for a tap, says its size, and loads once tapped', async () => {
  const total = 80 * 1024 * 1024;
  const calls = [];
  const read = async (path, options) => {
    calls.push(Boolean(options?.confirmSize));
    if (options?.confirmSize && !options.confirmSize(total)) throw new AttachmentDeferred(total);
    options?.onProgress?.(3, 3);
    return new Uint8Array([1, 2, 3]).buffer;
  };
  const h = mount({ kind: 'audio', path: '/attachments/long.mp3' }, { read, deferAbove: 8 * 1024 * 1024 });
  try {
    h.render();
    await settled();
    const tile = find(h.render(), (node) => node.type === 'button' && node.props.className?.includes('media-defer'));
    assert.ok(tile, 'a tap-to-load tile is shown');
    assert.match(text(tile), /Load song/);
    assert.match(text(tile), /80 MB/);
    tile.props.onClick();
    h.render();
    await settled();
    assert.equal(media(h.render()).type, 'audio');
    assert.deepEqual(calls, [true, false], 'the first read stops after the first page; the tap reads without that stop');
  } finally { h.unmount(); }
});

test('a file under the limit loads without a tap, and progress is shown while a big one loads', async () => {
  let report;
  const read = (path, options) => new Promise((resolve) => {
    assert.equal(options.confirmSize(1024), true);
    report = (loaded, total) => options.onProgress(loaded, total);
    resolve.keep = resolve;
    setImmediate(() => { report(3, 10); setImmediate(() => resolve(new Uint8Array([1]).buffer)); });
  });
  const h = mount({ kind: 'video', path: '/attachments/clip.mp4' }, { read, deferAbove: 8 * 1024 * 1024 });
  try {
    h.render();
    await new Promise((resolve) => setImmediate(resolve));
    const during = find(h.render(), (node) => node.type === 'progress');
    assert.equal(during?.props.value, 30, 'progress shows the share read so far');
    await settled(); await settled();
    assert.equal(media(h.render()).type, 'video');
  } finally { h.unmount(); }
});

test('a failed read says why and offers Try again; a file that will not play says so and offers Show in folder', async () => {
  let attempts = 0;
  const h = mount({ kind: 'audio', path: '/attachments/take.flac' }, { read: async () => { attempts++; if (attempts === 1) throw new Error('No such file or directory'); return new Uint8Array([1]).buffer; }, onReveal() {} });
  try {
    h.render();
    await settled();
    let tile = find(h.render(), (node) => node.props?.role === 'note');
    assert.match(text(tile), /The file is gone/);
    find(tile, (node) => node.type === 'button' && node.children.includes('Try again')).props.onClick();
    h.render();
    await settled();
    const player = media(h.render());
    assert.equal(player.type, 'audio');
    player.props.onError();
    tile = find(h.render(), (node) => node.props?.role === 'note');
    assert.match(text(tile), /can't play \.flac files/);
    assert.ok(find(tile, (node) => node.type === 'button' && node.children.includes('Show in folder')));
  } finally { h.unmount(); }
});

test('plain reasons and sizes', () => {
  assert.equal(mediaSize(900 * 1024), '900 KB');
  assert.equal(mediaSize(48 * 1024 * 1024), '48 MB');
  assert.equal(loadReason(new Error('frame of 11534336 bytes exceeds the limit')), 'Too large to load here');
  assert.equal(loadReason('denied'), "Couldn't load");
  assert.equal(playReason('a.mp3'), "This file won't play here");
  assert.equal(playReason('a.WEBM'), "This device can't play .webm files");
});
