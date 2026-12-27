import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";

register(new URL("./helpers/tsx-loader.mjs", import.meta.url), { parentURL: import.meta.url });
const React = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const motion = await import("../src/thinkingMotion.ts");
const { COMPANION_PHRASES } = await import("../src/liveCompanionEngine.ts");
const { ParticleActivity } = await import("../src/ParticleActivity.tsx");
const { ThinkingGlyph } = await import("../src/ThinkingGlyph.tsx");
const { PhoneWorkingTurn } = await import("../src/phone/PhoneWorkingTurn.tsx");
const phoneAppearance = await import("../src/phone/appearance.ts");

const {
  CYCLE_COLORS,
  DEFAULT_THINKING_INDICATOR,
  THINKING_SHAPES,
  beginThinking,
  clearThinking,
  createShapeBag,
  drawShape,
  endThinking,
  suspendThinking,
  thinkingShapeFor,
  fitCanvas,

  inkAt,
  logoGeometry,
  parseHex,
  readThinkingIndicator,
} = motion;

const noop = () => {};

/** A deterministic stand-in for Math.random. */
function seeded(seed = 1) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
}

// ---- Hex colors ----

test("hex input is trimmed and upper-cased, with or without the hash", () => {
  assert.equal(parseHex("00ff88"), "#00FF88");
  assert.equal(parseHex("  #00Ff88  "), "#00FF88");
  assert.equal(parseHex("ABCDEF"), "#ABCDEF");
});

test("anything that is not six hex digits is refused", () => {
  for (const bad of ["", "#123", "#1234567", "gggggg", "12345z", null, undefined, 12, {}, "# 123456"]) {
    assert.equal(parseHex(bad), null, `expected ${String(bad)} to be refused`);
  }
});

// ---- Saved preferences ----

test("a fresh profile gets the silver sphere with both switches off", () => {
  assert.deepEqual(readThinkingIndicator(null), DEFAULT_THINKING_INDICATOR);
  assert.deepEqual(readThinkingIndicator(undefined), { shape: "sphere", random: false, hex: "#DADDE2", cycle: false });
  assert.deepEqual(readThinkingIndicator("nonsense"), DEFAULT_THINKING_INDICATOR);
  assert.deepEqual(readThinkingIndicator(["sphere"]), DEFAULT_THINKING_INDICATOR);
});

test("each bad field falls back on its own and good neighbours survive", () => {
  assert.deepEqual(readThinkingIndicator({ shape: "torus", random: true, hex: "00ff88", cycle: true }), {
    shape: "torus", random: true, hex: "#00FF88", cycle: true,
  });
  assert.deepEqual(readThinkingIndicator({ shape: "banana", random: true, hex: "nope", cycle: true }), {
    shape: "sphere", random: true, hex: "#DADDE2", cycle: true,
  });
  assert.equal(readThinkingIndicator({ shape: "wave" }).shape, "wave");
});

test("only a literal true turns a switch on", () => {
  for (const truthy of ["true", 1, {}, "yes"]) {
    const read = readThinkingIndicator({ random: truthy, cycle: truthy });
    assert.equal(read.random, false);
    assert.equal(read.cycle, false);
  }
  assert.equal(readThinkingIndicator({ random: true }).random, true);
});

// ---- Random bag ----

test("the bag deals every shape once before any repeats", () => {
  const pick = createShapeBag(seeded(7));
  for (let round = 0; round < 50; round++) {
    const seen = new Set();
    for (let draw = 0; draw < THINKING_SHAPES.length; draw++) seen.add(pick());
    assert.equal(seen.size, THINKING_SHAPES.length);
    for (const shape of seen) assert.ok(THINKING_SHAPES.includes(shape));
  }
});

test("two full sets include every shape and never repeat back to back", () => {
  const pick = createShapeBag(seeded(99));
  const drawn = [];
  for (let i = 0; i < 2 * THINKING_SHAPES.length; i++) {
    const shape = pick();
    if (drawn.length) assert.notEqual(shape, drawn[drawn.length - 1]);
    drawn.push(shape);
  }
  const size = THINKING_SHAPES.length;
  assert.equal(new Set(drawn.slice(0, size)).size, size);
  assert.equal(new Set(drawn.slice(size)).size, size);
});

// ---- Turn identity ----

test("a turn keeps the shape it was given, and random draws once per turn", () => {
  clearThinking();
  const random = { ...DEFAULT_THINKING_INDICATOR, random: true };
  const first = beginThinking("run-a", random);
  assert.equal(beginThinking("run-a", random), first);
  const second = beginThinking("run-b", random);
  assert.notEqual(second, first);
  endThinking("run-a");
  assert.equal(beginThinking("run-a", random) === first, false);
  clearThinking();
});

test("shared and remounted views keep one shape, while detached history stays bounded", () => {
  clearThinking();
  const random = { ...DEFAULT_THINKING_INDICATOR, random: true };
  const first = beginThinking("pinned", random);
  assert.equal(beginThinking("pinned", random), first);
  suspendThinking("pinned");
  const second = beginThinking("detached", random);
  suspendThinking("detached");
  assert.equal(beginThinking("detached", random), second);
  suspendThinking("detached");
  for (let i = 0; i < 300; i++) {
    beginThinking(String(i), random);
    suspendThinking(String(i));
  }
  assert.equal(thinkingShapeFor("pinned"), first);
  assert.equal(thinkingShapeFor("detached"), undefined);
  endThinking("299");
  assert.equal(thinkingShapeFor("299"), undefined);
  clearThinking();
});

test("with random off every turn takes the chosen shape", () => {
  clearThinking();
  const prefs = { ...DEFAULT_THINKING_INDICATOR, shape: "helix" };
  assert.equal(beginThinking("run-a", prefs), "helix");
  assert.equal(beginThinking("run-b", prefs), "helix");
  clearThinking();
});

// ---- Color cycle ----

test("the cycle starts on mint, repeats every twelve seconds and stays valid", () => {
  assert.equal(inkAt(-0.001), CYCLE_COLORS[0], "a slightly early first frame starts on mint");
  assert.equal(inkAt(0), CYCLE_COLORS[0]);
  assert.equal(inkAt(12), inkAt(0));
  assert.equal(inkAt(24), inkAt(0));
  for (let i = 0; i < 1200; i++) assert.ok(parseHex(inkAt(i / 100)), `bad ink at ${i / 100}s`);
});

// ---- Shapes ----

test("every shape has dots that move", () => {
  assert.equal(THINKING_SHAPES.length, 18);
  for (const shape of THINKING_SHAPES) {
    const start = fakeCanvas(), later = fakeCanvas();
    drawShape(start.canvas, shape, 0, "#FFFFFF");
    drawShape(later.canvas, shape, 1.5, "#FFFFFF");
    assert.ok(start.arcs.length > 0, shape);
    assert.notDeepEqual(later.arcs, start.arcs, shape);
  }
});

const { activity, STAGES, stageFor } = await import("../src/particleShapes.ts");

test("only the branded symbol is named Apex, including old preferences", () => {
  assert.equal(motion.readThinkingIndicator({ shape: "apex" }).shape, "apex-deck");
  assert.equal(motion.SHAPE_NAMES["apex-deck"], "Apex");
  assert.equal(new Set(Object.values(motion.SHAPE_NAMES)).size, 18);
});

test("motion follows work with approval and writing taking precedence", () => {
  assert.equal(stageFor(true, "Waiting for you", "Searching"), "Approval");
  assert.equal(stageFor(false, "Writing…", "Running tests"), "Writing");
  assert.equal(stageFor(false, "Thinking", "Reading notes"), "Research");
  assert.equal(stageFor(false, "Running tests"), "Tools");
  assert.equal(stageFor(false, "Planning"), "Thinking");
  assert.ok(activity("Tools", 1).rate > activity("Thinking", 1).rate);
  assert.ok(activity("Approval", .44).scale > activity("Approval", 1.5).scale);
  assert.equal(activity("Done", 1.5).opacity, 0);
});

test("phone phase labels and unlabeled tool runs use the same motion as desktop", () => {
  assert.equal(stageFor(false, "Alfred is writing…"), "Writing");
  assert.equal(stageFor(false, "Writing Coach is thinking…"), "Thinking");
  assert.equal(stageFor(false, "Alfred is planning…"), "Thinking");
  assert.equal(stageFor(false, "Alfred is working…"), "Tools");
  assert.equal(stageFor(false, "Working"), "Tools");
  assert.equal(stageFor(false, "Working", "Reading notes"), "Research");
  assert.equal(stageFor(true, "Alfred is waiting for you…"), "Approval");
});

test("every activity renders finite particles for all shapes", () => {
  for (const shape of THINKING_SHAPES) for (const stage of STAGES) {
    const { canvas, arcs } = fakeCanvas();
    drawShape(canvas, shape, 1, "#FFFFFF", false, activity(stage, .44), .44);
    assert.ok(arcs.length && arcs.flat().every(Number.isFinite), shape + stage);
  }
});

// ---- Drawing ----

function fakeCanvas() {
  const arcs = [];
  const ctx = {
    globalAlpha: 1,
    save() {}, restore() {}, setTransform() {}, clearRect() {}, beginPath() {}, fill() {},
    arc(x, y, r) {
      assert.ok(r > 0 && this.globalAlpha >= 0 && this.globalAlpha <= 1);
      arcs.push([x, y, r]);
    },
  };
  return { arcs, canvas: { width: 144, height: 144, getContext: () => ctx } };
}

test("the logo keeps its prompt upright and passes rim dots in front and behind", () => {
  let front = false;
  let back = false;
  let min = Infinity;
  let max = 0;
  const base = logoGeometry(0.4).filter((dot) => dot[4]);
  const baseScale = base[0][0] / (-23 / 75);
  for (let m = 0; m < 1266; m++) {
    const seconds = m / 60;
    const pts = logoGeometry(seconds * 1.78 + 0.4);
    const prompt = pts.filter((dot) => dot[4]);
    assert.equal(prompt.length, 10);
    const scale = prompt[0][0] / (-23 / 75);
    assert.ok(scale >= 0.9399 && scale <= 1.0251);
    prompt.forEach((dot, i) => {
      assert.equal(dot[2], 0);
      for (const axis of [0, 1]) assert.ok(Math.abs(dot[axis] / scale - base[i][axis] / baseScale) < 1e-9);
    });
    const circles = [];
    const ctx = {
      globalCompositeOperation: "source-over", globalAlpha: 1,
      save() {}, restore() {}, setTransform() {}, clearRect() {}, beginPath() {}, fill() {},
      arc(x, y, r) {
        assert.ok(Math.max(Math.abs(x - 72), Math.abs(y - 72)) + r < 72);
        if (this.globalCompositeOperation !== "destination-out") circles.push([x, y, r]);
      },
    };
    drawShape({ width: 144, height: 144, getContext: () => ctx }, "apex-deck", seconds, "#ffffff");
    assert.equal(circles.length, 50);
    const start = pts.filter((dot) => !dot[4] && dot[2] <= 0).length;
    const glyph = circles.slice(start, start + 10);
    min = Math.min(min, glyph[0][2]);
    max = Math.max(max, glyph[0][2]);
    for (let i = 0; i < 50; i++) {
      const [x, y, r] = circles[i];
      if (glyph.some(([a, b, s]) => Math.hypot(x - a, y - b) < r + s)) {
        if (i < start) back = true;
        if (i >= start + 10) front = true;
      }
    }
  }
  assert.ok(front && back);
  assert.ok(max - min > 0.9);
});

test("drawing stays inside the canvas for every shape", () => {
  THINKING_SHAPES.forEach((shape) => {
    const { arcs, canvas } = fakeCanvas();
    drawShape(canvas, shape, 2.2, "#FFFFFF");
    assert.ok(arcs.length > 0, shape);
    for (const [x, y, r] of arcs) {
      assert.ok(Math.max(Math.abs(x - 72), Math.abs(y - 72)) + r <= 72.001, `${shape} left the canvas`);
    }
  });
});

test("a missing 2d context is survivable", () => {
  assert.doesNotThrow(() => drawShape({ width: 10, height: 10, getContext: () => null }, "sphere", 0, "#fff"));
});

test("the backing buffer follows the pixel ratio, capped at 3", () => {
  const canvas = { width: 0, height: 0 };
  const before = globalThis.devicePixelRatio;
  try {
    globalThis.devicePixelRatio = 2;
    fitCanvas(canvas, 22);
    assert.deepEqual([canvas.width, canvas.height], [44, 44]);
    globalThis.devicePixelRatio = 9;
    fitCanvas(canvas, 22);
    assert.deepEqual([canvas.width, canvas.height], [66, 66]);
  } finally {
    if (before === undefined) delete globalThis.devicePixelRatio;
    else globalThis.devicePixelRatio = before;
  }
});

// ---- The glyph in a working line ----

test("the decorative canvas leaves its size to CSS and allocates nothing during render", () => {
  const html = renderToStaticMarkup(React.createElement(ThinkingGlyph, { runKey: "k", prefs: DEFAULT_THINKING_INDICATOR }));
  assert.match(html, /class="thinking-glyph"/);
  assert.match(html, /aria-hidden="true"/);
  assert.doesNotMatch(html, /style=|width=|height=/);
  assert.equal(thinkingShapeFor("k"), undefined);
  clearThinking();
});

const workingTurn = (over = {}) => renderToStaticMarkup(React.createElement(PhoneWorkingTurn, {
  name: "Null", doing: "Null is thinking…", header: React.createElement("span", null, "Null"),
  open: false, progressId: "ph-progress-null", onToggle: noop, time: "4s", stepCount: 2,
  asking: false, companion: null, onStop: noop, ...over,
}));

test("desktop and phone pair one particle with a decorative phrase and a stable status", () => {
  const prefs = DEFAULT_THINKING_INDICATOR;
  const desktop = renderToStaticMarkup(React.createElement(ParticleActivity, { prefs, runKey: "desktop", status: "Thinking" }));
  const phone = workingTurn({ companion: "full", thinkingIndicator: prefs, runKey: "phone" });
  for (const html of [desktop, phone]) {
    const phrase = html.match(/class="lc-phrase" aria-hidden="true">([^<]+)</)?.[1];
    assert.ok(COMPANION_PHRASES.includes(phrase), phrase);
    assert.equal(html.match(/class="thinking-glyph"/g)?.length, 1);
    assert.equal(html.match(/role="status"/g)?.length, 1);
    assert.doesNotMatch(html, /working-dots|lc-mover/);
  }
  assert.match(desktop, /role="status">Thinking</);
  assert.match(phone, /role="status">Null is thinking…</);
  assert.match(phone, /aria-label="Null: Null is thinking. Show progress, 2 steps"/);
  assert.match(phone, /aria-label="Stop Null"/);
  clearThinking();
});

test("offline phone turns keep dots even with a saved indicator", () => {
  for (const thinkingIndicator of [null, DEFAULT_THINKING_INDICATOR]) {
    const html = workingTurn({ thinkingIndicator, doing: "Waiting for connection" });
    assert.match(html, /class="working-dots"/);
    assert.match(html, /role="status">Waiting for connection</);
    assert.doesNotMatch(html, /thinking-glyph|lc-phrase/);
  }
});

test("requests, writing, planning and named steps keep the particle and their real labels", () => {
  const prefs = DEFAULT_THINKING_INDICATOR;
  for (const label of ["Waiting for you", "Writing", "Planning", "Running tests"]) {
    const asking = label === "Waiting for you";
    const mode = asking ? "waiting" : "gentle";
    const desktop = renderToStaticMarkup(React.createElement(ParticleActivity, { prefs, runKey: "desktop", mode, status: label }));
    const phone = workingTurn({ doing: label, asking, companion: mode, thinkingIndicator: prefs });
    for (const html of [desktop, phone]) {
      assert.ok(html.includes(`class="lc-phrase" aria-hidden="true">${label}</span>`), html);
      assert.ok(html.includes(`role="status">${label}</span>`), html);
      assert.ok(html.includes(`data-mode="${mode}"`), html);
      assert.equal(html.match(/class="thinking-glyph"/g)?.length, 1);
      assert.equal(html.match(/role="status"/g)?.length, 1, "announced once");
      assert.doesNotMatch(html, /working-dots|lc-mover/);
    }
  }
  clearThinking();
});

// ---- The phone's own copy ----

test("the phone saves and reloads its own indicator choice", () => {
  const store = new Map();
  const storage = { getItem: (key) => store.get(key) ?? null, setItem: (key, value) => store.set(key, value) };
  assert.deepEqual(phoneAppearance.loadPhoneThinkingIndicator(storage), DEFAULT_THINKING_INDICATOR);
  assert.equal(phoneAppearance.savePhoneThinkingIndicator(storage, { shape: "cube", random: false, hex: "#00FF88", cycle: false }), true);
  assert.deepEqual(phoneAppearance.loadPhoneThinkingIndicator(storage), { shape: "cube", random: false, hex: "#00FF88", cycle: false });
});

test("garbage or blocked storage falls back instead of throwing", () => {
  assert.deepEqual(phoneAppearance.loadPhoneThinkingIndicator({ getItem: () => "{oops" }), DEFAULT_THINKING_INDICATOR);
  assert.deepEqual(phoneAppearance.loadPhoneThinkingIndicator({ getItem: () => { throw new Error("blocked"); } }), DEFAULT_THINKING_INDICATOR);
  assert.equal(phoneAppearance.savePhoneThinkingIndicator({ setItem: () => { throw new Error("full"); } }, DEFAULT_THINKING_INDICATOR), false);
});

test("the phrase shimmers on a continuous loop, tinted by the saved colour", () => {
  const css = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  const phrase = css.match(/\n\.lc-phrase \{[^}]+\}/)?.[0] ?? "";
  // The glyph moves the band in its own frames. A CSS animation of a background
  // repaints the words on every frame the display can show.
  assert.match(phrase, /background-position: var\(--lc-sweep, 100%\) 0;/);
  assert.doesNotMatch(phrase, /animation/);
  assert.doesNotMatch(css, /lc-shimmer/);
  assert.match(phrase, /background-clip: text/);
  assert.match(phrase, /-webkit-background-clip: text/);
  assert.match(phrase, /color: transparent/);
  // The band is tinted from the chosen ink, never a hardcoded colour.
  assert.match(phrase, /--lc-shine-hi: color-mix\(in srgb, var\(--lc-ink\)/);
  // Cycling drives the words from the very ink the shape is drawn with, so the
  // two cannot drift apart the way a separate hue rotation can.
  assert.match(css, /\.lc\[data-cycle="true"\] \.lc-phrase \{\s*--lc-shine-base: var\(--lc-ink\);/);
  assert.doesNotMatch(css, /lc-shine-hue/);
  // Reduced motion freezes it to one flat colour.
  const reduced = css.match(/@media \(prefers-reduced-motion: reduce\) \{[\s\S]{0,400}?\.lc-phrase \{[^}]+\}/)?.[0] ?? "";
  assert.match(reduced, /background-image: none/);
  assert.match(reduced, /color: var\(--lc-shine-base\)/);
  // The waiting amber still wins over the default grey, and over the cycle.
  assert.match(css, /\.lc\[data-mode="waiting"\] \.lc-phrase \{\s*--lc-shine-base: var\(--warn\);/);
  assert.ok(css.indexOf('.lc[data-mode="waiting"] .lc-phrase') > css.indexOf('.lc[data-cycle="true"] .lc-phrase'), 'amber is declared after the cycle so it wins');
});

test("the glyph publishes each frame's ink so the words follow the shape", () => {
  const glyph = readFileSync(new URL("../src/ThinkingGlyph.tsx", import.meta.url), "utf8");
  // One colour sequence feeds both the canvas and the words.
  assert.match(glyph, /const ink = cycle \? inkAt\(seconds\) : hex;/);
  assert.match(glyph, /drawShape\(node, selected, phase, ink, preview, style, seconds\);/);
  assert.match(glyph, /setProperty\("--lc-ink", ink\)/);
  const line = readFileSync(new URL("../src/ParticleActivity.tsx", import.meta.url), "utf8");
  assert.ok(line.includes('stage={stageFor(mode === "waiting", status, activity)}'));
  assert.match(line, /ref=\{shell\}/);
});

test("the live line carries the saved ink and the cycle flag for the sweep", () => {
  const prefs = { ...DEFAULT_THINKING_INDICATOR, hex: "#00FF88", cycle: true };
  const html = renderToStaticMarkup(React.createElement(ParticleActivity, { prefs, runKey: "ink", status: "Thinking" }));
  assert.match(html, /style="--lc-ink:#00FF88"/);
  assert.match(html, /data-cycle="true"/);
  const still = renderToStaticMarkup(React.createElement(ParticleActivity, { prefs: DEFAULT_THINKING_INDICATOR, runKey: "ink2", status: "Thinking" }));
  assert.doesNotMatch(still, /data-cycle/);
  clearThinking();
});

test("the phone keeps the sweep and its amber state", () => {
  const phoneCss = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");
  // The phone override recolours the band rather than replacing the sweep with a flat colour.
  assert.match(phoneCss, /\.ph-working\.asking \.lc\[data-mode="waiting"\] \.lc-phrase,\s*\n\.ph-working \.lc\[data-mode="waiting"\] \.lc-phrase \{ --lc-shine-base: var\(--amber\); \}/);
  assert.doesNotMatch(phoneCss, /\.ph-working[^{]*\.lc-phrase \{[^}]*color: var\(--amber\)/);
});

test("desktop and phone display the same contextual batch only on normal turns", () => {
  const prefs = DEFAULT_THINKING_INDICATOR;
  const phrases = ["Chasing pixels…", "Untangling toolbar styles…"];
  const activity = "Reading toolbar layout";
  const desktop = renderToStaticMarkup(React.createElement(ParticleActivity, { prefs, runKey: "desk", status: "Working", phrases, activity }));
  const props = { thinkingIndicator: prefs, workingPhrases: phrases, activity };
  const phone = workingTurn({ ...props, companion: "full" });
  for (const html of [desktop, phone]) {
    assert.match(html, /class="lc-phrase" aria-hidden="true">Untangling toolbar styles…</);
    assert.doesNotMatch(html, /Reading toolbar layout/);
    assert.equal(html.match(/role="status"/g)?.length, 1);
  }
  for (const companion of ["waiting", "gentle", null]) {
    assert.doesNotMatch(workingTurn({ ...props, companion }), /Chasing pixels|Untangling toolbar/);
  }
  clearThinking();
});
