import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
import { mediaKey, mediaName } from '../src/media/kinds.ts';
import { messageMediaLinks } from '../src/media/links.ts';
import { claimPlayback, releasePlayback } from '../src/media/playback.ts';
import { resolveProvider } from '../src/media/providers.ts';

function compileTsx(relPath) {
  const source = fs.readFileSync(new URL(relPath, import.meta.url), 'utf8');
  return transform(
    source.replace(/^import[\s\S]*?;\n/gm, '').replace(/^export /gm, ''),
    { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' },
  ).code;
}

const React = {
  Fragment: Symbol('Fragment'),
  createElement: (type, props, ...children) => ({
    type,
    props: props ?? {},
    children: children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false),
  }),
};

function findAll(node, predicate, out = []) {
  if (!node || typeof node !== 'object') return out;
  if (predicate(node)) out.push(node);
  if (Array.isArray(node.children)) {
    for (const child of node.children) findAll(child, predicate, out);
  }
  return out;
}

function makeHarness() {
  const embedCode = compileTsx('../src/media/EmbedCard.tsx');
  const linkedCode = compileTsx('../src/media/LinkedMedia.tsx');
  const states = [];
  const refs = [];
  const effectDeps = [];
  const effectCleanups = [];
  const contextValues = new Map();
  let stateCursor = 0;
  let refCursor = 0;
  let effectCursor = 0;

  const createContext = (defaultValue) => ({
    defaultValue,
    Provider: ({ value, children }) => ({ type: '__ctx', ctxValue: value, ctxRef: null, children }),
  });

  const MediaPinContext = createContext(null);
  const MediaView = (props) => ({ type: 'MediaView', props, children: [] });

  const useState = (initial) => {
    const idx = stateCursor++;
    if (!(idx in states)) states[idx] = typeof initial === 'function' ? initial() : initial;
    return [states[idx], (next) => { states[idx] = typeof next === 'function' ? next(states[idx]) : next; }];
  };
  const useRef = (initial) => {
    const idx = refCursor++;
    if (!(idx in refs)) refs[idx] = { current: initial };
    return refs[idx];
  };
  const useEffect = (fn, deps) => {
    const idx = effectCursor++;
    const prev = effectDeps[idx];
    const changed = !deps || !prev || deps.length !== prev.length || deps.some((d, i) => !Object.is(d, prev[i]));
    if (changed) {
      if (typeof effectCleanups[idx] === 'function') effectCleanups[idx]();
      effectDeps[idx] = deps;
      effectCleanups[idx] = fn();
    }
  };
  const useMemo = (fn) => fn();
  const useContext = (ctx) => (contextValues.has(ctx) ? contextValues.get(ctx) : ctx.defaultValue);

  const { EmbedCard, EmbedTitleContext } = new Function(
    'React', 'createContext', 'useContext', 'useEffect', 'useRef', 'useState',
    'mediaName', 'claimPlayback', 'releasePlayback', 'resolveProvider',
    `${embedCode}\nreturn { EmbedCard, EmbedTitleContext };`,
  )(React, createContext, useContext, useEffect, useRef, useState, mediaName, claimPlayback, releasePlayback, resolveProvider);

  const { LinkedMedia } = new Function(
    'React', 'useContext', 'useMemo', 'useState',
    'EmbedTitleContext', 'mediaKey', 'messageMediaLinks', 'MediaPinContext', 'MediaView',
    `${linkedCode}\nreturn { LinkedMedia };`,
  )(React, useContext, useMemo, useState, EmbedTitleContext, mediaKey, messageMediaLinks, MediaPinContext, MediaView);

  const resetCursors = () => { stateCursor = 0; refCursor = 0; effectCursor = 0; };
  const unmount = () => {
    for (let i = 0; i < effectCleanups.length; i++) {
      if (typeof effectCleanups[i] === 'function') effectCleanups[i]();
      effectCleanups[i] = undefined;
    }
  };
  return { EmbedCard, EmbedTitleContext, LinkedMedia, MediaPinContext, contextValues, resetCursors, unmount };
}

test('EmbedCard is click-to-load, pauses other playback, uses strict sandbox and offers Open', () => {
  const h = makeHarness();
  const opened = [];
  const paused = [];
  const prior = { pause: () => paused.push('prior') };
  claimPlayback(prior);

  try {
    h.resetCursors();
    const collapsed = h.EmbedCard({
      url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      title: 'Demo video',
      onOpenLink: (u) => opened.push(u),
    });

    assert.equal(findAll(collapsed, (n) => n.type === 'iframe').length, 0, 'no iframe before click');
    assert.equal(findAll(collapsed, (n) => n.type === 'img').length, 0, 'no third-party thumbnail before click');

    const openBtn = findAll(collapsed, (n) => n.type === 'button' && n.children.includes('Open'))[0];
    assert.ok(openBtn, 'Open action present before click');
    openBtn.props.onClick();
    assert.deepEqual(opened, ['https://www.youtube.com/watch?v=dQw4w9WgXcQ']);

    const trigger = findAll(collapsed, (n) => n.type === 'button' && n.props.className === 'media-embed-trigger')[0];
    assert.ok(trigger, 'click-to-load trigger present');
    trigger.props.onClick();
    assert.deepEqual(paused, ['prior'], 'loading an embed pauses any previously active player');

    h.resetCursors();
    const expanded = h.EmbedCard({
      url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      title: 'Demo video',
      onOpenLink: (u) => opened.push(u),
    });
    const iframes = findAll(expanded, (n) => n.type === 'iframe');
    assert.equal(iframes.length, 1);
    assert.equal(iframes[0].props.src, 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ');
    assert.equal(iframes[0].props.sandbox, 'allow-scripts allow-same-origin allow-presentation');
    assert.equal(iframes[0].props.referrerPolicy, 'strict-origin-when-cross-origin');
    assert.doesNotMatch(iframes[0].props.allow, /autoplay|microphone|camera|geolocation/);

    const openAfter = findAll(expanded, (n) => n.type === 'button' && n.children.includes('Open'))[0];
    assert.ok(openAfter, 'Open action stays available after loading');

    // Starting another player (e.g. an mp3 or host video) unloads the embed frame
    const nextPaused = [];
    const nextPlayer = { pause: () => nextPaused.push('next') };
    claimPlayback(nextPlayer);

    h.resetCursors();
    const afterOtherStarted = h.EmbedCard({
      url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      title: 'Demo video',
      onOpenLink: (u) => opened.push(u),
    });
    assert.equal(findAll(afterOtherStarted, (n) => n.type === 'iframe').length, 0, 'embed unloads when another player claims playback');

    // Tapping Play again pauses the other player and reloads the iframe
    const reTrigger = findAll(afterOtherStarted, (n) => n.type === 'button' && n.props.className === 'media-embed-trigger')[0];
    assert.ok(reTrigger);
    reTrigger.props.onClick();
    assert.deepEqual(nextPaused, ['next'], 're-loading embed pauses the other active player');

    h.resetCursors();
    const reloaded = h.EmbedCard({
      url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      title: 'Demo video',
      onOpenLink: (u) => opened.push(u),
    });
    assert.equal(findAll(reloaded, (n) => n.type === 'iframe').length, 1, 'embed reloads after tapping Play again');
  } finally {
    h.unmount();
    releasePlayback(prior);
  }
});

test('EmbedCard never loads an iframe for a non-allowlisted address', () => {
  const h = makeHarness();
  h.resetCursors();
  const tree = h.EmbedCard({ url: 'https://evil.example/watch?v=dQw4w9WgXcQ', onOpenLink() {} });
  assert.equal(findAll(tree, (n) => n.type === 'iframe').length, 0);
  assert.equal(findAll(tree, (n) => n.props?.className === 'media-embed-trigger').length, 0);
});

test('LinkedMedia keeps direct media click-to-load before handing off to MediaView, and supports Pin', () => {
  const h = makeHarness();
  const pinned = [];
  const opened = [];
  h.contextValues.set(h.MediaPinContext, (item) => pinned.push(item));

  // Render DirectMediaCard through LinkedMedia with one direct mp4 link
  h.resetCursors();
  const root = h.LinkedMedia({
    text: 'Watch https://cdn.example.com/clips/demo.mp4',
    onOpenLink: (u) => opened.push(u),
  });
  assert.ok(root);
  const directEl = root.children[0];
  assert.equal(typeof directEl.type, 'function');

  // Render collapsed DirectMediaCard
  h.resetCursors();
  const collapsed = directEl.type(directEl.props);
  assert.equal(findAll(collapsed, (n) => n.type === 'MediaView' || n.type === 'video').length, 0, 'no video requested before tap');

  const pinBtn = findAll(collapsed, (n) => n.type === 'button' && n.children.includes('Pin'))[0];
  assert.ok(pinBtn);
  pinBtn.props.onClick();
  assert.deepEqual(pinned, [{ kind: 'video', url: 'https://cdn.example.com/clips/demo.mp4' }]);

  const openBtn = findAll(collapsed, (n) => n.type === 'button' && n.children.includes('Open'))[0];
  assert.ok(openBtn);
  openBtn.props.onClick();
  assert.deepEqual(opened, ['https://cdn.example.com/clips/demo.mp4']);

  const trigger = findAll(collapsed, (n) => n.type === 'button' && n.props.className === 'media-embed-trigger')[0];
  trigger.props.onClick();

  // Re-render DirectMediaCard after click: now delegates to MediaView with {kind, url}
  h.resetCursors();
  const expanded = directEl.type(directEl.props);
  assert.equal(expanded.type.name, 'MediaView');
  assert.deepEqual(expanded.props.item, { kind: 'video', url: 'https://cdn.example.com/clips/demo.mp4' });
});

test('LinkedMedia passes provider embeds to MediaView with markdown title context', () => {
  const h = makeHarness();
  h.resetCursors();
  const root = h.LinkedMedia({
    text: 'Listen to [Daft Punk](https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT)',
    onOpenLink() {},
  });
  assert.ok(root);
  const providerEl = root.children[0];
  assert.equal(providerEl.props.value, 'Daft Punk');
  const mediaView = providerEl.children[0];
  assert.equal(mediaView.type.name, 'MediaView');
  assert.deepEqual(mediaView.props.item, {
    kind: 'embed',
    url: 'https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT',
  });
});
