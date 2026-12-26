import { drawParticles, particleBrush, type MotionStyle } from "./particleShapes.ts";

// The thinking indicator: 18 pulsating particle shapes drawn on a small
// canvas. Ported from the supplied reference engine and kept dependency-free.
//
// Time is in seconds and unbounded, so a long turn keeps moving smoothly. The
// same drawing function serves the chat row and the settings preview.

export const THINKING_SHAPES = ["sphere", "torus", "helix", "cube", "wave", "supernova", "tetrahedron", "apex-deck", "atom", "infinity", "black-hole", "dna-sphere", "neural-network", "saturn", "tesseract", "lotus", "mobius-strip", "fractal"] as const;
export type ThinkingShape = (typeof THINKING_SHAPES)[number];

/** What each shape is called in Settings. */
export const SHAPE_NAMES: Record<ThinkingShape, string> = {
  "sphere": "Sphere",
  "torus": "Torus",
  "helix": "Helix",
  "cube": "Cube",
  "wave": "Wave",
  "supernova": "Supernova",
  "tetrahedron": "3D Triangle",
  "apex-deck": "Apex",
  "atom": "Atom",
  "infinity": "Infinity",
  "black-hole": "Black Hole",
  "dna-sphere": "DNA Sphere",
  "neural-network": "Neural Network",
  "saturn": "Saturn",
  "tesseract": "Tesseract",
  "lotus": "Lotus",
  "mobius-strip": "Möbius Strip",
  "fractal": "Fractal",
};

/** First launch and Reset: a silver sphere, both modes off. */
export const DEFAULT_THINKING_HEX = "#DADDE2";

/** The colour cycle's stops, mint through lime and back to mint. */
export const CYCLE_COLORS = ["#88F1C5", "#75CAFF", "#B79AFF", "#FF96AF", "#FFBB71", "#E4EB86"] as const;

/** One transition takes two seconds, so the whole period is twelve. */
export const CYCLE_STEP_SECONDS = 2;

/** What the Appearance page saves for this feature. */
export interface ThinkingIndicator {
  shape: ThinkingShape;
  /** A fresh random shape per turn, drawn from a shuffled bag. */
  random: boolean;
  /** The saved fixed colour, kept while cycling is on. */
  hex: string;
  cycle: boolean;
}

export const DEFAULT_THINKING_INDICATOR: ThinkingIndicator = {
  shape: "sphere",
  random: false,
  hex: DEFAULT_THINKING_HEX,
  cycle: false,
};

/** Six hex digits with an optional leading #, trimmed and upper-cased. */
export function parseHex(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return /^#?[0-9a-f]{6}$/i.test(trimmed) ? `#${trimmed.slice(-6).toUpperCase()}` : null;
}

const isShape = (value: unknown): value is ThinkingShape => typeof value === "string" && (THINKING_SHAPES as readonly string[]).includes(value);

/** Read saved preferences, dropping each bad field on its own. */
export function readThinkingIndicator(raw: unknown): ThinkingIndicator {
  const saved = raw !== null && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  const d = DEFAULT_THINKING_INDICATOR;
  return {
    shape: saved.shape === "apex" ? "apex-deck" : isShape(saved.shape) ? saved.shape : d.shape,
    // Only a literal true turns a switch on.
    random: saved.random === true,
    hex: parseHex(saved.hex) ?? d.hex,
    cycle: saved.cycle === true,
  };
}

const PI = Math.PI;
const S = Math.sin;
const C = Math.cos;

/** The colour at `t` seconds, eased per channel through the stops. */
export function inkAt(t: number): string {
  // The first animation frame can be timestamped just before the effect starts.
  const n = (Math.max(0, t) % (CYCLE_STEP_SECONDS * CYCLE_COLORS.length)) / CYCLE_STEP_SECONDS;
  const i = Math.floor(n);
  const f = (1 - C(PI * (n - i))) / 2;
  const channel = (stop: number, at: number) => parseInt(CYCLE_COLORS[stop % CYCLE_COLORS.length].slice(at, at + 2), 16);
  return `#${[1, 3, 5]
    .map((at) => Math.round(channel(i, at) * (1 - f) + channel(i + 1, at) * f).toString(16).padStart(2, "0"))
    .join("")}`.toUpperCase();
}

/**
 * A bag of all seven shapes in random order. A reshuffle never repeats the
 * shape drawn just before it, so seven draws give every shape exactly once.
 */
export function createShapeBag(random: () => number = Math.random): () => ThinkingShape {
  let pool: ThinkingShape[] = [];
  let last: ThinkingShape | null = null;
  return () => {
    if (pool.length === 0) {
      pool = [...THINKING_SHAPES];
      for (let i = pool.length - 1; i > 0; i--) {
        const j = Math.floor(random() * (i + 1));
        [pool[i], pool[j]] = [pool[j], pool[i]];
      }
      const tail = pool.length - 1;
      if (last !== null && pool[tail] === last) {
        const j = Math.floor(random() * tail);
        [pool[tail], pool[j]] = [pool[j], pool[tail]];
      }
    }
    last = pool.pop() ?? "sphere";
    return last;
  };
}

/** One session-wide bag, shared by every thread on this client. */
const sessionBag = createShapeBag();

// A particle can disappear while a turn is stalled or offline, or for a tab switch.
// Keep mounted turns pinned and only a bounded history of detached shapes.
// A detached entry holds no canvases, timers, preferences or thread content.
const assigned = new Map<string, { shape: ThinkingShape; mounts: number }>();
const recent = new Map<string, ThinkingShape>();
const MAX_RECENT_TURNS = 256;

/** Acquire one mounted view of the turn. Only the first view draws from the bag. */
export function beginThinking(runKey: string, prefs: Pick<ThinkingIndicator, "shape" | "random">): ThinkingShape {
  const known = assigned.get(runKey);
  if (known) {
    known.mounts++;
    return known.shape;
  }
  const shape = recent.get(runKey) ?? (prefs.random ? sessionBag() : prefs.shape);
  recent.delete(runKey);
  assigned.set(runKey, { shape, mounts: 1 });
  return shape;
}

/** A view went away. Another view or a later remount may still need this shape. */
export function suspendThinking(runKey: string): void {
  const entry = assigned.get(runKey);
  if (!entry || --entry.mounts > 0) return;
  assigned.delete(runKey);
  recent.set(runKey, entry.shape);
  if (recent.size > MAX_RECENT_TURNS) recent.delete(recent.keys().next().value!);
}

export function thinkingShapeFor(runKey: string): ThinkingShape | undefined {
  return assigned.get(runKey)?.shape ?? recent.get(runKey);
}

/** A turn finished, was cancelled or failed. */
export function endThinking(runKey: string): void {
  assigned.delete(runKey);
  recent.delete(runKey);
}

export function clearThinking(): void {
  assigned.clear();
  recent.clear();
}

type Point = [number, number, number, number];

/** A logo dot: position, glow, and whether it belongs to the upright prompt. */
type LogoPoint = [number, number, number, number, boolean];

/**
 * The approved Apex-Deck mark: 40 rim dots turning around an upright, pulsing
 * `>_`. Rim dots carry depth so the painter can put each one in front of or
 * behind the prompt. Taken from the reference engine, which supersedes the
 * earlier logo treatments.
 */
export function logoGeometry(a: number): LogoPoint[] {
  const pts: LogoPoint[] = [];
  const phase = (a - 0.4) / 1.78 * 2 * PI / 21.087;
  const beat = 6 * phase;
  const yaw = 3 * phase;
  const elevation = 0.19;
  const pulse = 0.5 + 0.5 * C(2 * beat - 0.9);
  const emit = (X: number, Y: number, inner: boolean) => {
    const x = (X - 123) / 75;
    const y = (Y - 120) / 75;
    if (inner) {
      const scale = 0.94 + 0.085 * pulse;
      pts.push([x * scale, y * scale, 0, pulse, true]);
      return;
    }
    const q = beat - 2.6 * x - 2 * y;
    const glow = (0.5 + 0.5 * C(q)) ** 3;
    const r = 0.95 + 0.045 * C(2 * beat - 0.9) + 0.024 * S(q) + 0.018 * glow;
    const depth = x * r * S(yaw);
    const z = depth * C(elevation) - y * r * S(elevation);
    pts.push([x * r * C(yaw), y * r * C(elevation) + depth * S(elevation), z, glow, false]);
  };
  const trace = (path: [number, number][], inner = false) => {
    for (let j = 1; j < path.length; j++) {
      const [x, y] = path[j - 1];
      const [u, v] = path[j];
      const count = Math.round(Math.hypot(u - x, v - y) / (inner ? 9 : 11));
      for (let n = 0; n < count; n++) emit(x + (u - x) * n / count, y + (v - y) * n / count, inner);
    }
    if (inner) {
      const last = path[path.length - 1];
      emit(last[0], last[1], true);
    }
  };
  // The diamond, then the two strokes of `>` and the underscore.
  trace([[123, 45], [198, 120], [123, 195], [48, 120], [123, 45]]);
  trace([[100, 104], [118, 122], [98, 143]], true);
  trace([[125, 143], [146, 143]], true);
  return pts.sort((one, two) => one[2] - two[2] || Number(one[4]) - Number(two[4]));
}

/** The dots for one shape at `a` seconds, back to front. */
export function geometry(k: number, a: number): Point[] {
  // The logo keeps its own geometry, which carries depth and a prompt flag.
  if (k === 7) return logoGeometry(a).map(([x, y, z, glow]) => [x, y, z, glow] as Point);
  const pts: Point[] = [];
  const p = (x: number, y: number, z = 0) => pts.push([x, y, z, 0]);
  const phase = (a - 0.4) / 1.78 * 2 * PI / 21.087;
  const beat = 6 * phase;
  if (k === 0) {
    // Six travelling pulses per loop. Every dot stays on the same moving surface.
    const turn = -2 * phase;
    const tilt = 0.33 * S(3 * phase);
    const wave = beat - 1.39;
    const dx = -0.924 * S(wave);
    const dy = -0.382 * S(wave);
    const dz = C(wave);
    for (let i = 0; i < 68; i++) {
      const y0 = (i + 0.5) / 34 - 1;
      const r = Math.sqrt(1 - y0 * y0);
      const angle = i * 2.39996 + turn;
      const x = r * S(angle);
      const y = y0 * C(tilt) - r * C(angle) * S(tilt);
      const z = y0 * S(tilt) + r * C(angle) * C(tilt);
      const d = x * dx + y * dy + z * dz;
      const glow = Math.max(0, d) ** 5;
      const flex = 0.047 * S(beat * 2 + 3.4 * y - 2 * x) + 0.032 * C(beat + 4 * x + 1.6 * z);
      const radius = 0.935 + 0.049 * C(beat * 2 - 0.9) + flex + 0.066 * glow;
      pts.push([x * radius, y * radius, z * radius, glow]);
    }
    return pts.sort((one, two) => one[2] - two[2]);
  }
  if (k === 1) for (let i = 0; i < 20; i++) for (let j = 0; j < 5; j++) { const b = j * PI * 0.4 + a; const r = 0.74 + 0.24 * C(b); p(r * C(i * PI / 10), r * S(i * PI / 10), 0.24 * S(b)); }
  if (k === 2) for (let i = 0; i < 24; i++) { const y = i / 12 - 0.96; for (const s of [-1, 1]) p(s * 0.49 * C(y * 5 + a), y, s * 0.49 * S(y * 5 + a)); if (i % 3 === 0) p(0, y); }
  if (k === 3) for (let i = -3; i <= 3; i++) for (const j of [-3, 3]) for (const l of [-3, 3]) { p(i * 0.19, j * 0.19, l * 0.19); if (Math.abs(i) < 3) { p(j * 0.19, i * 0.19, l * 0.19); p(j * 0.19, l * 0.19, i * 0.19); } }
  if (k === 4) for (let i = -6; i <= 6; i++) { const h = 0.46 + 0.33 * S(i * 0.75 - a * 2); for (let j = -3; j <= 3; j++) p(i * 0.16, j * h / 3, 0.7 * C(i * 0.75 - a * 2)); }
  if (k === 6) {
    const corners: [number, number, number][] = [[0, -1, 0]];
    for (let i = 0; i < 3; i++) {
      const angle = i * 2 * PI / 3 + 0.38;
      corners.push([Math.sqrt(8) / 3 * S(angle), 1 / 3, Math.sqrt(8) / 3 * C(angle)]);
    }
    corners.forEach((corner, i) => {
      p(...corner);
      for (let j = 0; j < i; j++) for (let n = 1; n < 9; n++) {
        const along = corner.map((value, axis) => value + (corners[j][axis] - value) * n / 9) as [number, number, number];
        p(...along);
      }
    });
  }
  const u = [-a, 0.3 * S(a), 0, a * 0.65, 0, 0, a * 0.67][k];
  const v = [0.28 * S(a * 0.72), 0.86 * S(a * 0.74), 0, 0.55, 0, 0, -0.38 + 0.36 * S(a * 0.73)][k];
  const w = [0.26, a * 0.44, 0.44, 0.14, 0, 0, 0.19 * S(a * 0.54)][k];
  return pts.map(([startX, startY, startZ, _glow]) => {
    let x = startX;
    let y = startY;
    let z = startZ;
    // A travelling compression follows the surface in object space.
    const q = beat - 2.3 * x - 1.8 * y + 1.65 * z;
    const glow = (0.5 + 0.5 * C(q)) ** 3;
    const r = 0.875 + 0.065 * C(2 * beat - 0.9) + 0.07 * glow + 0.034 * S(q + 2 * y);
    if (k === 1) z += 0.078 * S(q);
    if (k === 2) { const flex = 1 + 0.16 * S(beat - 4 * y); x *= flex; z *= flex; y += 0.044 * S(q); }
    if (k === 3 || k === 6) { x += 0.038 * S(beat + 3 * y); y += 0.04 * C(beat + 3 * z); z += 0.036 * S(beat + 3 * x); }
    if (k === 4) y *= 1 + 0.22 * C(q);
    x *= r; y *= r; z *= r;
    const spunX = x * C(u) + z * S(u);
    const spunZ = z * C(u) - x * S(u);
    const spunY = y * C(v) - spunZ * S(v);
    return [spunX * C(w) - spunY * S(w), spunY * C(w) + spunX * S(w), spunZ * C(v) + y * S(v), glow] as Point;
  }).sort((one, two) => one[2] - two[2]);
}

/**
 * Paint one shape. `small` brightens and enlarges it a little for the settings
 * thumbnails, where the canvas is only 48 CSS pixels across.
 */
export function drawShape(canvas: HTMLCanvasElement, shape: ThinkingShape, seconds: number, ink: string, small = false, style?: MotionStyle, clock = seconds): void {
  const target = canvas.getContext("2d");
  if (!target) return;
  const k = THINKING_SHAPES.indexOf(shape);
  target.save();
  target.setTransform(canvas.width / 144, 0, 0, canvas.height / 144, 0, 0);
  target.clearRect(0, 0, 144, 144);
  target.fillStyle = ink;
  const ctx = style ? particleBrush(target, style, clock * 5.8) : target;
  if (k === 5 || k >= 8) {
    drawParticles(ctx, k, seconds, small);
    target.restore();
    return;
  }
  if (k === 7) {
    // Far half, then the prompt, then the near half. Clearing only the pixels
    // under each nearer dot keeps crossings readable in one colour.
    const layers: [number, number, number, number][][] = [[], [], []];
    for (const [x, y, z, glow, inner] of logoGeometry(seconds * 1.78 + 0.4)) {
      const f = 1 / (1 - 0.235 * z);
      const radius = inner ? 3.22 + 0.94 * glow : (3.18 + 0.92 * z + 0.88 * glow) * f;
      const alpha = inner ? 0.68 + 0.3 * glow : Math.min(1, 0.53 + 0.38 * z + 0.27 * glow);
      layers[inner ? 1 : z > 0 ? 2 : 0].push([72 + x * 60 * f, 72 + y * 60 * f, radius, alpha]);
    }
    layers.forEach((dots, index) => {
      if (index) {
        ctx.globalCompositeOperation = "destination-out";
        ctx.globalAlpha = 1;
        for (const [x, y, r] of dots) {
          ctx.beginPath();
          ctx.arc(x, y, r + 1.55, 0, PI * 2);
          ctx.fill();
        }
        ctx.globalCompositeOperation = "source-over";
      }
      for (const [x, y, r, alpha] of dots) {
        ctx.globalAlpha = alpha;
        ctx.beginPath();
        ctx.arc(x, y, r, 0, PI * 2);
        ctx.fill();
      }
    });
    target.restore();
    return;
  }
  for (const [x, y, z, glow] of geometry(k < 0 ? 0 : k, seconds * 1.78 + 0.4)) {
    if (k === 0) {
      const front = (1 + z) * 0.5;
      const light = glow * (0.25 + 0.75 * front);
      ctx.globalAlpha = Math.min(1, (0.105 + 0.17 * front + 0.63 * light) * (small ? 1.28 : 1));
      ctx.beginPath();
      ctx.arc(72 + x * 61, 72 + y * 61, 2.85 + 1.34 * front + 4.15 * light, 0, PI * 2);
      ctx.fill();
      continue;
    }
    const depth = Math.min(1, Math.max(0, (1 + z) / 2));
    // The 3D triangle leans into the screen, so nearer dots grow.
    const perspective = k === 6 ? 1 / (1 - 0.19 * z) : 1;
    const px = x * perspective;
    const py = y * perspective;
    const light = glow * (0.48 + 0.52 * depth);
    ctx.globalAlpha = Math.min(1, (0.165 + 0.39 * depth * depth + 0.52 * light) * (small ? 1.22 : 1));
    const size = (3.05 + 2.55 * depth * depth + 2.65 * light) * (small ? 1.06 : 1);
    ctx.beginPath();
    ctx.arc(72 + px * 60, 72 + py * 60, size, 0, PI * 2);
    ctx.fill();
  }
  target.restore();
}

/** Size the backing buffer for the device pixel ratio, capped at 3x. */
export function fitCanvas(canvas: HTMLCanvasElement, cssSize: number): void {
  const ratio = Math.min(3, Math.max(1, Math.round(globalThis.devicePixelRatio || 1)));
  canvas.width = Math.round(cssSize * ratio);
  canvas.height = Math.round(cssSize * ratio);
}
