/**
 * The companion's twelve 18x18 pixel-art shapes.
 *
 * Each shape uses two theme-relative neutral tones (`p` primary, `s` secondary)
 * on a transparent 18x18 grid, normalized for optical weight and centered mass
 * so every silhouette reads clearly at 18px and rotates smoothly. No emojis,
 * fonts, bitmaps, or hardcoded colors live in the artwork.
 */

export type CompanionShapeId =
  | "apex" | "crystal" | "spark" | "cube" | "hex" | "hourglass"
  | "bolt" | "orbit" | "gear" | "ghost" | "invader" | "duck";

/** Rows run top to bottom, columns left to right: "p" primary, "s" secondary, "." empty. */
export interface CompanionShape {
  id: CompanionShapeId;
  label: string;
  rows: readonly string[];
}

export interface CompanionPixel {
  x: number;
  y: number;
  tone: "p" | "s";
}

export const COMPANION_SHAPES: readonly CompanionShape[] = [
  {
    id: "apex",
    label: "Apex Deck",
    // Faithful to branding/macos/Vectors/AppIconCompact.svg: hollow two-tone pixel diamond with >_.
    rows: [
      "..................",
      "........pp........",
      ".......pppp.......",
      "......pp..pp......",
      ".....pp....pp.....",
      "....pp......pp....",
      "...pp.p......pp...",
      "..pp...p......pp..",
      ".pp.....p......pp.",
      ".ss....p.......ss.",
      "..ss..p.......ss..",
      "...ss....sss.ss...",
      "....ss......ss....",
      ".....ss....ss.....",
      "......ss..ss......",
      ".......ssss.......",
      "........ss........",
      "..................",
    ],
  },
  {
    id: "crystal",
    label: "Sparkle",
    rows: [
      "..................",
      "........pp........",
      "........pp........",
      ".......pppp.......",
      ".......pssp.......",
      "......ppsspp......",
      ".....pppssppp.....",
      "...pppppssppppp...",
      ".pppppppssppppppp.",
      ".pppppppssppppppp.",
      "...pppppssppppp...",
      ".....pppssppp.....",
      "......ppsspp......",
      ".......pssp.......",
      ".......pppp.......",
      "........pp........",
      "........pp........",
      "..................",
    ],
  },
  {
    id: "spark",
    label: "Starburst",
    rows: [
      "..................",
      "........pp........",
      "........pp........",
      "..ss....pp....ss..",
      "...ss...pp...ss...",
      "....ss..pp..ss....",
      ".....ssppppss.....",
      "......pppppp......",
      ".pppppppppppppppp.",
      ".pppppppppppppppp.",
      "......pppppp......",
      ".....ssppppss.....",
      "....ss..pp..ss....",
      "...ss...pp...ss...",
      "..ss....pp....ss..",
      "........pp........",
      "........pp........",
      "..................",
    ],
  },
  {
    id: "cube",
    label: "Isometric cube",
    rows: [
      "..................",
      "........pp........",
      "......pppppp......",
      "....pppppppppp....",
      "..pppppppppppppp..",
      "....pppppppppp....",
      "..s...pppppp...p..",
      "..sss...pp...ppp..",
      "..sssss....ppppp..",
      "..ssssss..pppppp..",
      "..ssssss..pppppp..",
      "..ssssss..pppppp..",
      "..ssssss..pppppp..",
      "...sssss..ppppp...",
      ".....sss..ppp.....",
      ".......s..p.......",
      "..................",
      "..................",
    ],
  },
  {
    id: "hex",
    label: "Hex Core",
    rows: [
      "..................",
      "..................",
      ".....pppppppp.....",
      "....pppppppppp....",
      "...pppppppppppp...",
      "..pppp......pppp..",
      "..ppp..ssss..ppp..",
      ".ppp..ssssss..ppp.",
      ".ppp..ssppss..ppp.",
      ".ppp..ssppss..ppp.",
      ".ppp..ssssss..ppp.",
      "..ppp..ssss..ppp..",
      "..pppp......pppp..",
      "...pppppppppppp...",
      "....pppppppppp....",
      ".....pppppppp.....",
      "..................",
      "..................",
    ],
  },
  {
    id: "hourglass",
    label: "Hourglass",
    rows: [
      "..................",
      "..................",
      "..pppppppppppppp..",
      "..ssssssssssssss..",
      "...pp........pp...",
      "....pp.ssss.pp....",
      ".....ppsssspp.....",
      "......ppsspp......",
      ".......pppp.......",
      ".......pppp.......",
      "......pp..pp......",
      ".....pp.ss.pp.....",
      "....pp.ssss.pp....",
      "...pp.ssssss.pp...",
      "...ppsssssssspp...",
      "..ssssssssssssss..",
      "..pppppppppppppp..",
      "..................",
    ],
  },
  {
    id: "bolt",
    label: "Lightning bolt",
    rows: [
      "..................",
      ".........ppppp....",
      "........pppppp....",
      ".......pppppp.....",
      "......pppppp......",
      ".....pppppp.......",
      "....pppppp........",
      "...pppppppppppp...",
      "...ppppppppppps...",
      "........ppppps....",
      ".......ppppps.....",
      "......ppppps......",
      ".....ppppps.......",
      "....ppppps........",
      "...ppppps.........",
      "...pppps..........",
      "...ppp............",
      "..................",
    ],
  },
  {
    id: "orbit",
    label: "Saturn",
    rows: [
      "..................",
      "..................",
      "..............sss.",
      ".............ssss.",
      "......pppppp.sss..",
      ".....pppppppp.s...",
      "....pppppppppp....",
      "....ppppppp.ss....",
      "....ppppp.sssp....",
      "....pppp.ssspp....",
      "....pp.ssspppp....",
      "...p.ssspppppp....",
      "..ssss..ppppp.....",
      ".ssss..pppppp.....",
      ".sss..............",
      "..................",
      "..................",
      "..................",
    ],
  },
  {
    id: "gear",
    label: "Cog",
    rows: [
      "..................",
      "..................",
      ".......pppp.......",
      "...pp..pppp..pp...",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "...pppssssssppp...",
      ".ppppps....sppppp.",
      ".ppppps....sppppp.",
      ".ppppps....sppppp.",
      ".ppppps....sppppp.",
      "...pppssssssppp...",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "...pp..pppp..pp...",
      ".......pppp.......",
      "..................",
      "..................",
    ],
  },
  {
    id: "ghost",
    label: "Ghost",
    rows: [
      "..................",
      "..................",
      ".....pppppppp.....",
      "....pppppppppp....",
      "...pppppppppppp...",
      "..pppppppppppppp..",
      "..pppssppppssppp..",
      "..pppssppppssppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      "..pppspppspppspp..",
      "..ppp.pppppp.ppp..",
      "..pp...pppp...pp..",
      "..................",
    ],
  },
  {
    id: "invader",
    label: "Invader",
    rows: [
      "..................",
      "..................",
      "..................",
      "....ss......ss....",
      ".....ss....ss.....",
      "....pppppppppp....",
      "...pppppppppppp...",
      "..ppppssppsspppp..",
      "..pppppppppppppp..",
      "..pppppppppppppp..",
      ".pppppppppppppppp.",
      ".pp.pppppppppp.pp.",
      ".pp.pp......pp.pp.",
      ".pp..ppp..ppp..pp.",
      ".....ss....ss.....",
      "..................",
      "..................",
      "..................",
    ],
  },
  {
    id: "duck",
    label: "Rubber Duck",
    rows: [
      "..................",
      "..................",
      ".........ppppp....",
      "........ppppppp...",
      "........pppsppps..",
      "........pppppppss.",
      "........pppppppss.",
      ".........ppppp....",
      "..pp....pppppp....",
      "..ppp..pppppppp...",
      "..pppppppppppppp..",
      "..pppppssssspppp..",
      "...ppppsssssppp...",
      "...pppppppppppp...",
      "....pppppppppp....",
      ".....ssssssss.....",
      "..................",
      "..................",
    ],
  },
];

const BY_ID = new Map(COMPANION_SHAPES.map((shape) => [shape.id, shape]));

/** Return the matching shape, falling back to the first shape for unknown ids. */
export function companionShape(id: string | null | undefined): CompanionShape {
  return (id && BY_ID.get(id as CompanionShapeId)) || COMPANION_SHAPES[0];
}

export const COMPANION_SHAPE_IDS: readonly CompanionShapeId[] = COMPANION_SHAPES.map((shape) => shape.id);

const PIXEL_CACHE = new Map<CompanionShapeId, readonly CompanionPixel[]>();

/**
 * Individual pixels of a shape ordered radially around the 18x18 center.
 * Sorting by angle then radius keeps pixel-by-pixel midair rearrangements
 * centered and cohesive instead of scanning left-to-right.
 */
export function companionShapePixels(id: CompanionShapeId | string): readonly CompanionPixel[] {
  const shape = companionShape(id);
  const cached = PIXEL_CACHE.get(shape.id);
  if (cached) return cached;
  const pixels: CompanionPixel[] = [];
  shape.rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      const tone = row[x];
      if (tone === "p" || tone === "s") pixels.push({ x, y, tone });
    }
  });
  pixels.sort((a, b) => {
    const angleA = Math.atan2(a.y - 8.5, a.x - 8.5);
    const angleB = Math.atan2(b.y - 8.5, b.x - 8.5);
    if (Math.abs(angleA - angleB) > 0.08) return angleA - angleB;
    const radA = (a.x - 8.5) ** 2 + (a.y - 8.5) ** 2;
    const radB = (b.x - 8.5) ** 2 + (b.y - 8.5) ** 2;
    return radA - radB;
  });
  PIXEL_CACHE.set(shape.id, pixels);
  return pixels;
}

export interface MorphPixelPair {
  fromX: number;
  fromY: number;
  toX: number;
  toY: number;
  tone: "p" | "s";
  /** "move" stays opaque throughout 40%–64%; "out" exits early; "in" enters late. */
  kind: "move" | "out" | "in";
}

/**
 * Build a deterministic pixel-by-pixel rearrangement plan from shape A to shape B.
 * Matched pixels stay opaque for the entire transition so there is never an empty
 * frame, while surplus pixels fold cleanly into or out of the nearest neighbor.
 */
export function buildMorphPlan(fromId: CompanionShapeId | string, toId: CompanionShapeId | string): MorphPixelPair[] {
  const from = companionShapePixels(fromId);
  const to = companionShapePixels(toId);
  const shared = Math.min(from.length, to.length);
  const pairs: MorphPixelPair[] = [];

  for (let i = 0; i < shared; i++) {
    const a = from[i];
    const b = to[i];
    pairs.push({ fromX: a.x, fromY: a.y, toX: b.x, toY: b.y, tone: b.tone, kind: "move" });
  }
  for (let i = shared; i < from.length; i++) {
    const a = from[i];
    const target = to[i % to.length];
    pairs.push({ fromX: a.x, fromY: a.y, toX: target.x, toY: target.y, tone: a.tone, kind: "out" });
  }
  for (let i = shared; i < to.length; i++) {
    const b = to[i];
    const origin = from[i % from.length];
    pairs.push({ fromX: origin.x, fromY: origin.y, toX: b.x, toY: b.y, tone: b.tone, kind: "in" });
  }
  return pairs;
}

/**
 * Render one shape as compact inline SVG markup with horizontal run-length
 * merged rects so idle layers keep a tiny DOM footprint.
 */
export function companionShapeMarkup(id: CompanionShapeId | string): string {
  const shape = companionShape(id);
  const parts: string[] = [];
  shape.rows.forEach((row, y) => {
    let x = 0;
    while (x < row.length) {
      const tone = row[x];
      if (tone === ".") { x++; continue; }
      let run = 1;
      while (x + run < row.length && row[x + run] === tone) run++;
      const cls = tone === "p" ? "lc-p" : "lc-s";
      parts.push(`<rect class="${cls}" x="${x}" y="${y}" width="${run}" height="1"/>`);
      x += run;
    }
  });
  return `<svg class="lc-art" viewBox="0 0 18 18" width="18" height="18" shape-rendering="crispEdges" aria-hidden="true" data-shape="${shape.id}">${parts.join("")}</svg>`;
}
