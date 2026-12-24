import test from "node:test";
import assert from "node:assert/strict";
import {
  SEQUENCE, WAKE_MAX, TAP_MAX, createFieldState, shapeReach, wakeForce,
  pointerMove, pointerTap, prune, frontRadius, gridSize, rainbowHue,
  hexToRgb, glowMix, frameIntervalMs, idleVisibility,
} from "../src/landing/engine.ts";
import { DEFAULT_LANDING_TEXTURE, readLandingTexture, readSettings } from "../src/settings.ts";
import { createLandingRenderer } from "../src/landing/renderer.ts";

function makeRendererHarness({ withWindowListeners = true, inIframe = false } = {}) {
  const prev = {
    document: globalThis.document,
    window: globalThis.window,
    requestAnimationFrame: globalThis.requestAnimationFrame,
    cancelAnimationFrame: globalThis.cancelAnimationFrame,
    performance: globalThis.performance,
  };
  let nowMs = 1000;
  let nextRaf = 1;
  const rafs = new Map();
  const docListeners = new Map();
  const winListeners = new Map();
  const topListeners = new Map();
  const addTo = (map, type, fn) => {
    if (!map.has(type)) map.set(type, new Set());
    map.get(type).add(fn);
  };
  const removeFrom = (map, type, fn) => {
    map.get(type)?.delete(fn);
  };
  const emit = (map, type) => {
    for (const fn of [...(map.get(type) ?? [])]) fn();
  };

  let hidden = false;
  let focused = true;
  let iframeFocused = !inIframe;
  const counts = {
    drawArrays: 0,
    uniformLookups: 0,
    textures: 0,
    framebuffers: 0,
    rafScheduled: 0,
    rafCancelled: 0,
  };

  const gl = {
    VERTEX_SHADER: 0x8b31,
    FRAGMENT_SHADER: 0x8b30,
    COMPILE_STATUS: 0x8b81,
    LINK_STATUS: 0x8b82,
    TEXTURE_2D: 0x0de1,
    RGBA: 0x1908,
    RGBA8: 0x8058,
    UNSIGNED_BYTE: 0x1401,
    UNPACK_FLIP_Y_WEBGL: 0x9240,
    TEXTURE_MIN_FILTER: 0x2801,
    TEXTURE_MAG_FILTER: 0x2800,
    TEXTURE_WRAP_S: 0x2802,
    TEXTURE_WRAP_T: 0x2803,
    LINEAR: 0x2601,
    NEAREST: 0x2600,
    CLAMP_TO_EDGE: 0x812f,
    FRAMEBUFFER: 0x8d40,
    COLOR_ATTACHMENT0: 0x8ce0,
    TRIANGLES: 0x0004,
    COLOR_BUFFER_BIT: 0x4000,
    BLEND: 0x0be2,
    SRC_ALPHA: 0x0302,
    ONE_MINUS_SRC_ALPHA: 0x0303,
    TEXTURE0: 0x84c0,
    TEXTURE1: 0x84c1,
    createShader: () => ({}),
    shaderSource() {},
    compileShader() {},
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    deleteShader() {},
    createProgram: () => ({}),
    attachShader() {},
    linkProgram() {},
    getProgramParameter: () => true,
    getProgramInfoLog: () => "",
    deleteProgram() {},
    createTexture: () => { counts.textures += 1; return {}; },
    deleteTexture() {},
    bindTexture() {},
    pixelStorei() {},
    texImage2D() {},
    texParameteri() {},
    createFramebuffer: () => { counts.framebuffers += 1; return {}; },
    deleteFramebuffer() {},
    bindFramebuffer() {},
    framebufferTexture2D() {},
    createVertexArray: () => ({}),
    deleteVertexArray() {},
    bindVertexArray() {},
    getExtension: () => null,
    getUniformLocation: () => { counts.uniformLookups += 1; return {}; },
    viewport() {},
    useProgram() {},
    uniform1f() {},
    uniform2f() {},
    uniform3f() {},
    uniform1i() {},
    uniform1iv() {},
    uniform4fv() {},
    activeTexture() {},
    clearColor() {},
    clear() {},
    enable() {},
    blendFunc() {},
    drawArrays() { counts.drawArrays += 1; },
  };

  const docObj = {
    get hidden() { return hidden; },
    hasFocus: () => (inIframe ? iframeFocused : focused),
    createElement: () => ({
      width: 0,
      height: 0,
      getContext: (kind) => kind === "2d" ? { clearRect() {}, fillText() {} } : null,
    }),
    ...(withWindowListeners ? {
      addEventListener: (type, fn) => addTo(docListeners, type, fn),
      removeEventListener: (type, fn) => removeFrom(docListeners, type, fn),
    } : {}),
  };

  const topDocObj = {
    get hidden() { return hidden; },
    hasFocus: () => focused,
  };

  const topObj = {
    document: topDocObj,
    addEventListener: (type, fn) => addTo(topListeners, type, fn),
    removeEventListener: (type, fn) => removeFrom(topListeners, type, fn),
  };

  const winObj = {
    devicePixelRatio: 1,
    ...(withWindowListeners ? {
      addEventListener: (type, fn) => addTo(winListeners, type, fn),
      removeEventListener: (type, fn) => removeFrom(winListeners, type, fn),
    } : {}),
    ...(inIframe ? { top: topObj } : {}),
  };

  globalThis.document = docObj;
  globalThis.window = winObj;
  globalThis.performance = { now: () => nowMs };
  globalThis.requestAnimationFrame = (cb) => {
    const id = nextRaf++;
    counts.rafScheduled += 1;
    rafs.set(id, cb);
    return id;
  };
  globalThis.cancelAnimationFrame = (id) => {
    if (rafs.delete(id)) counts.rafCancelled += 1;
  };

  const canvas = { width: 0, height: 0, getContext: (kind) => kind === "webgl2" ? gl : null };
  const renderer = createLandingRenderer(canvas, DEFAULT_LANDING_TEXTURE);
  assert.ok(renderer, "stubbed WebGL2 renderer should initialize");

  const stepFrames = (frames, stepMs = 50) => {
    for (let i = 0; i < frames; i++) {
      nowMs += stepMs;
      const pending = [...rafs.entries()];
      rafs.clear();
      for (const [, cb] of pending) cb(nowMs);
    }
  };

  return {
    renderer,
    counts,
    rafs,
    docListeners,
    winListeners,
    topListeners,
    stepFrames,
    setHidden(value, dispatch = true) {
      hidden = value;
      if (dispatch && withWindowListeners) emit(docListeners, "visibilitychange");
    },
    setFocused(value, dispatch = true) {
      focused = value;
      if (!inIframe) iframeFocused = value;
      if (dispatch && withWindowListeners) emit(inIframe ? topListeners : winListeners, value ? "focus" : "blur");
    },
    setIframeFocused(value, dispatch = true) {
      iframeFocused = value;
      if (dispatch && withWindowListeners) emit(winListeners, value ? "focus" : "blur");
    },
    emitPageHide(persisted = false) {
      for (const fn of [...(winListeners.get("pagehide") ?? [])]) fn({ persisted });
    },
    cleanup() {
      renderer.destroy();
      globalThis.document = prev.document;
      globalThis.window = prev.window;
      globalThis.requestAnimationFrame = prev.requestAnimationFrame;
      globalThis.cancelAnimationFrame = prev.cancelAnimationFrame;
      globalThis.performance = prev.performance;
    },
  };
}

test("glyph sequence is 42 chars", () => {
  assert.equal(SEQUENCE.length, 42);
});

test("shapeReach: circle is radial, diamond is Manhattan", () => {
  assert.equal(shapeReach(10, 0, "circle"), 10);
  assert.equal(shapeReach(10, 0, "diamond"), 10);
  assert.equal(shapeReach(0, -7, "diamond"), 7);
  // At 45 degrees the diamond reach is d * sqrt(2).
  const d = Math.hypot(10, 10);
  assert.ok(Math.abs(shapeReach(10, 10, "diamond") - d * Math.SQRT2) < 1e-9);
  assert.ok(Math.abs(shapeReach(3, 4, "circle") - 5) < 1e-9);
});

test("wakeForce: slow drift does nothing, fast saturates", () => {
  assert.equal(wakeForce(0, 100), 0);
  assert.equal(wakeForce(60, 100), 0);
  assert.ok(wakeForce(800, 1e9) > 0.999);
  assert.ok(wakeForce(400, 100) > 0 && wakeForce(400, 100) < 1);
  assert.equal(wakeForce(Number.NaN, 100), 0);
  assert.equal(wakeForce(800, 0), 0);
});

test("pointerMove: emission needs 18px and 35ms, ring capped at 48", () => {
  const s = createFieldState(0);
  pointerMove(s, 0, 0, 0);
  assert.equal(pointerMove(s, 10, 0, 0.05), null); // too short
  assert.equal(pointerMove(s, 30, 0, 0.06) === null || s.wakes.length <= 1, true);
  // Fast sustained sweep: 60px every 40ms = 1500 px/s.
  let t = 0.1;
  for (let i = 0; i < 80; i++) { t += 0.04; pointerMove(s, 30 + i * 60, 0, t); }
  assert.ok(s.wakes.length > 0);
  assert.ok(s.wakes.length <= WAKE_MAX);
});

test("pointerMove: touch never warms", () => {
  const s = createFieldState(0);
  pointerMove(s, 0, 0, 0, "touch");
  pointerMove(s, 500, 0, 0.1, "touch");
  assert.equal(s.wakes.length, 0);
});

test("pointerTap: every 3rd tap is shaped, buffer capped at 6", () => {
  const s = createFieldState(0);
  const shapes = [];
  for (let i = 0; i < 7; i++) shapes.push(pointerTap(s, 0, 0, i * 0.1, "diamond").shape);
  assert.deepEqual(shapes, ["circle", "circle", "diamond", "circle", "circle", "diamond", "circle"]);
  assert.equal(s.taps.length, TAP_MAX);
  const c = createFieldState(0);
  assert.equal(pointerTap(c, 0, 0, 0, "circle").shape, "circle");
  pointerTap(c, 0, 0, 0.1, "circle");
  assert.equal(pointerTap(c, 0, 0, 0.2, "circle").shape, "circle");
});

test("front radius starts at 0 and asymptotes to 620", () => {
  assert.equal(frontRadius(0), 0);
  assert.ok(frontRadius(1.3) > 380 && frontRadius(1.3) < 400);
  assert.ok(frontRadius(20) < 620 && frontRadius(20) > 619.9);
});

test("prune expires wakes at 2.4s and taps at 3.6s", () => {
  const s = createFieldState(0);
  s.wakes.push({ x: 0, y: 0, dx: 1, dy: 0, len: 5, force: 1, at: 0 });
  s.taps.push({ x: 0, y: 0, at: 0, shape: "circle" });
  prune(s, 2.39);
  assert.equal(s.wakes.length, 1);
  prune(s, 2.4);
  assert.equal(s.wakes.length, 0);
  assert.equal(s.taps.length, 1);
  prune(s, 3.6);
  assert.equal(s.taps.length, 0);
});

test("grid sizing uses 6.5x13 cells", () => {
  assert.deepEqual(gridSize(650, 130), { cols: 100, rows: 10 });
  assert.deepEqual(gridSize(0, 0), { cols: 0, rows: 0 });
});

test("rainbow hue wraps and speed 0 freezes it", () => {
  for (const t of [0, 1, 100, 10000]) {
    const h = rainbowHue(123, 45, t, 1);
    assert.ok(h >= 0 && h < 360);
  }
  assert.equal(rainbowHue(10, 10, 0, 0), rainbowHue(10, 10, 999, 0));
});

test("hex and glow color math stay in gamut", () => {
  assert.deepEqual(hexToRgb("#3def91"), [0x3d / 255, 0xef / 255, 0x91 / 255]);
  assert.deepEqual(hexToRgb("#fff"), [1, 1, 1]);
  assert.equal(hexToRgb("mint"), null);
  assert.equal(hexToRgb("#12345"), null);
  for (const v of glowMix([0, 0, 0], 1)) assert.ok(v >= 0 && v <= 1);
  assert.deepEqual(glowMix([0.2, 0.4, 0.6], 0), [0.2, 0.4, 0.6]);
});

test("frame intervals and settle", () => {
  const s = createFieldState(0);
  assert.equal(frameIntervalMs(s, 0), 40);
  pointerTap(s, 0, 0, 0, "diamond");
  assert.equal(frameIntervalMs(s, 0), 10);
  prune(s, 200);
  assert.equal(frameIntervalMs(s, 200), 83);
  assert.equal(idleVisibility(s, 100), 1);
  assert.ok(idleVisibility(s, 184) > 0 && idleVisibility(s, 184) < 1);
  assert.equal(idleVisibility(s, 300), 0);
});

test("landing settings round-trip and corrupt per-field", () => {
  const good = { enabled: false, mode: "single", color: "#AABBCC", rainbowSpeed: 2.5, rippleShape: "circle" };
  assert.deepEqual(readLandingTexture(good), { ...good, color: "#aabbcc" });
  assert.deepEqual(readLandingTexture(null), DEFAULT_LANDING_TEXTURE);
  const bad = readLandingTexture({ enabled: "yes", mode: "plaid", color: "mint", rainbowSpeed: Number.NaN, rippleShape: "heart" });
  assert.deepEqual(bad, DEFAULT_LANDING_TEXTURE);
  assert.equal(readLandingTexture({ rainbowSpeed: 99 }).rainbowSpeed, 3);
  assert.equal(readLandingTexture({ rainbowSpeed: -1 }).rainbowSpeed, 0);
});

test("readSettings keeps the rest of the file when landing texture is corrupt", () => {
  const read = readSettings({
    newBotAccess: "ask",
    landingTexture: { mode: "plaid", color: "#12xx56", rainbowSpeed: "fast" },
  });
  assert.equal(read.newBotAccess, "ask");
  assert.deepEqual(read.landingTexture, DEFAULT_LANDING_TEXTURE);
  // Older files without the field stay without it.
  assert.equal(readSettings({}).landingTexture, undefined);
});

test("renderer pauses rAF and WebGL draws when hidden to 0x0 and resumes cleanly without reallocating", () => {
  const h = makeRendererHarness();
  try {
    const lookupsAfterInit = h.counts.uniformLookups;
    assert.ok(lookupsAfterInit > 0, "uniform locations cached at construction");

    // Starts hidden at 0x0: start() must not schedule rAF or draw.
    h.renderer.resize(0, 0);
    h.renderer.start();
    assert.equal(h.rafs.size, 0, "no rAF scheduled while 0x0");
    h.stepFrames(20);
    assert.equal(h.counts.drawArrays, 0, "zero draw calls while initially hidden");

    // Visible: schedules rAF and draws 2 passes per rendered frame.
    h.renderer.resize(400, 300);
    assert.equal(h.rafs.size, 1, "single rAF scheduled once visible");
    const texturesAfterFirstSize = h.counts.textures;
    const fbosAfterFirstSize = h.counts.framebuffers;
    h.stepFrames(20);
    assert.equal(h.counts.drawArrays, 40, "draws 2 passes per frame while visible");
    assert.equal(h.counts.uniformLookups, lookupsAfterInit, "no per-frame getUniformLocation queries");

    // Hidden again (display:none -> 0x0): cancels rAF and stops drawing.
    h.counts.drawArrays = 0;
    h.renderer.resize(0, 0);
    assert.equal(h.rafs.size, 0, "rAF cancelled immediately when resized to 0x0");
    h.stepFrames(20);
    assert.equal(h.counts.drawArrays, 0, "zero draw calls while hidden after being visible");

    // Revealed again at the exact same size: resumes rAF without recreating wind FBO/texture.
    h.renderer.resize(400, 300);
    assert.equal(h.rafs.size, 1, "rAF resumes on same-size reveal");
    assert.equal(h.counts.textures, texturesAfterFirstSize, "reuses wind texture on same-size reveal");
    assert.equal(h.counts.framebuffers, fbosAfterFirstSize, "reuses wind framebuffer on same-size reveal");
    h.stepFrames(20);
    assert.equal(h.counts.drawArrays, 40, "draws resume cleanly after reveal");
  } finally {
    h.cleanup();
  }
});

test("renderer pauses on setVisible(false), window blur, and document visibilitychange, and cleans up listeners", () => {
  const h = makeRendererHarness();
  try {
    h.renderer.resize(400, 300);
    h.renderer.start();
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 10);

    // Explicit visibility prop toggle stops rAF even at non-zero dimensions.
    h.counts.drawArrays = 0;
    h.renderer.setVisible(false);
    assert.equal(h.rafs.size, 0, "setVisible(false) cancels rAF");
    h.stepFrames(10);
    assert.equal(h.counts.drawArrays, 0, "zero draws while setVisible(false)");

    h.renderer.setVisible(true);
    assert.equal(h.rafs.size, 1, "setVisible(true) resumes rAF");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 10);

    // Window blur pauses rAF; focus resumes it.
    h.counts.drawArrays = 0;
    h.setFocused(false);
    assert.equal(h.rafs.size, 0, "blur cancels rAF");
    h.stepFrames(10);
    assert.equal(h.counts.drawArrays, 0);

    h.setFocused(true);
    assert.equal(h.rafs.size, 1, "focus resumes rAF");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 10);

    // Document hidden pauses rAF; visible resumes it.
    h.counts.drawArrays = 0;
    h.setHidden(true);
    assert.equal(h.rafs.size, 0, "visibilitychange(hidden) cancels rAF");
    h.stepFrames(10);
    assert.equal(h.counts.drawArrays, 0);

    h.setHidden(false);
    assert.equal(h.rafs.size, 1, "visibilitychange(visible) resumes rAF");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 10);

    // Destroy removes all document/window listeners and cancels rAF.
    h.renderer.destroy();
    assert.equal(h.rafs.size, 0);
    assert.equal(h.docListeners.get("visibilitychange")?.size ?? 0, 0, "visibilitychange listener removed");
    assert.equal(h.winListeners.get("focus")?.size ?? 0, 0, "focus listener removed");
    assert.equal(h.winListeners.get("blur")?.size ?? 0, 0, "blur listener removed");
    assert.equal(h.winListeners.get("pagehide")?.size ?? 0, 0, "pagehide listener removed");
    assert.equal(h.winListeners.get("pageshow")?.size ?? 0, 0, "pageshow listener removed");
  } finally {
    h.cleanup();
  }
});

test("renderer drawStatic skips hidden surfaces and draws once visible", () => {
  const h = makeRendererHarness();
  try {
    h.renderer.resize(0, 0);
    h.renderer.drawStatic();
    assert.equal(h.counts.drawArrays, 0, "drawStatic skips 0x0 canvas");

    h.renderer.resize(400, 300);
    h.renderer.setVisible(false);
    h.renderer.drawStatic();
    assert.equal(h.counts.drawArrays, 0, "drawStatic skips invisible surface");

    h.renderer.setVisible(true);
    h.renderer.drawStatic();
    assert.equal(h.counts.drawArrays, 2, "drawStatic draws once visible");
  } finally {
    h.cleanup();
  }
});

test("renderer inside a same-origin iframe tracks top-window focus and cleans up on pagehide", () => {
  const h = makeRendererHarness({ inIframe: true });
  try {
    // Starts with focus in the parent Settings page (iframeDoc.hasFocus() === false, topDoc.hasFocus() === true).
    h.renderer.resize(400, 300);
    h.renderer.start();
    assert.equal(h.winListeners.get("blur")?.size ?? 0, 1, "binds blur on iframe window too");
    assert.equal(h.topListeners.get("blur")?.size ?? 0, 1, "binds blur on top window");
    assert.equal(h.rafs.size, 1, "animates while parent Settings window holds focus");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 10, "draws while iframe itself is unfocused but top window is focused");

    // Clicking inside iframe then back to parent keeps animating.
    h.counts.drawArrays = 0;
    h.setIframeFocused(true);
    h.stepFrames(3);
    assert.equal(h.counts.drawArrays, 6, "draws while iframe is focused");

    h.counts.drawArrays = 0;
    h.setIframeFocused(false);
    h.setFocused(true);
    assert.equal(h.rafs.size, 1, "stays active when focus returns to parent Settings");
    h.stepFrames(3);
    assert.equal(h.counts.drawArrays, 6);

    // Blurring the OS window while focus was in iframe pauses via iframe blur.
    h.counts.drawArrays = 0;
    h.setIframeFocused(true);
    h.setFocused(false, false);
    h.setIframeFocused(false, true);
    assert.equal(h.rafs.size, 0, "pauses when OS window blurs from iframe focus");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 0);

    // Refocusing the OS window directly into iframe resumes via iframe focus.
    h.setFocused(true, false);
    h.setIframeFocused(true, true);
    assert.equal(h.rafs.size, 1, "resumes when OS window refocuses into iframe");
    h.stepFrames(3);
    assert.equal(h.counts.drawArrays, 6);

    // Blurring the OS window while focus was in parent pauses via top blur.
    h.counts.drawArrays = 0;
    h.setIframeFocused(false, false);
    h.setFocused(false, true);
    assert.equal(h.rafs.size, 0, "pauses when top window blurs");
    h.stepFrames(5);
    assert.equal(h.counts.drawArrays, 0);

    // Removing the iframe fires pagehide (persisted: false) without React unmount;
    // renderer must tear down and detach parent-window listeners.
    h.emitPageHide(false);
    assert.equal(h.topListeners.get("focus")?.size ?? 0, 0, "pagehide removes top-window focus listener");
    assert.equal(h.topListeners.get("blur")?.size ?? 0, 0, "pagehide removes top-window blur listener");
    assert.equal(h.winListeners.get("focus")?.size ?? 0, 0, "pagehide removes iframe focus listener");
    assert.equal(h.winListeners.get("blur")?.size ?? 0, 0, "pagehide removes iframe blur listener");
    assert.equal(h.winListeners.get("pagehide")?.size ?? 0, 0, "pagehide removes pagehide listener");
    assert.equal(h.docListeners.get("visibilitychange")?.size ?? 0, 0, "pagehide removes visibilitychange listener");
  } finally {
    h.cleanup();
  }
});
