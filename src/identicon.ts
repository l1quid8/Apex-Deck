/** Squares along each side of an avatar. */
export const GRID = 10;
/** Columns drawn from the seed; the rest mirror them. */
const HALF = GRID / 2;

/** One square of a participant's 10×10 avatar. */
export interface IdenticonCell {
  on: boolean;
  /** Step in the diagonal shimmer while the participant works: row + column, 0 to 18. */
  wave: number;
}

const MIN_LIT = 28;
const MAX_LIT = 72;

/** FNV-1a, 32-bit. Small and stable, which is all a picture needs. */
function hash(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** Spreads a hash over all 32 bits (murmur3's finalizer), so the two draws
 *  below don't resemble each other. */
function mix(n: number): number {
  let h = n;
  h = Math.imul(h ^ (h >>> 16), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return (h ^ (h >>> 16)) >>> 0;
}

/** The left five columns, row by row: 25 bits for the top five rows, 25 for the bottom. */
function halfFrom(h: number): boolean[] {
  const draws = [mix(h), mix(h + 0x9e3779b9)];
  return Array.from({ length: GRID * HALF }, (_, i) => ((draws[Math.floor(i / 25)] >>> (i % 25)) & 1) === 1);
}

/** A left half and its mirror image, row by row. */
function mirrored(half: boolean[]): boolean[] {
  return Array.from({ length: GRID * GRID }, (_, i) => {
    const col = i % GRID;
    return half[Math.floor(i / GRID) * HALF + (col < HALF ? col : GRID - 1 - col)];
  });
}

/** The cells of the avatar drawn from `seed`, mirrored left to right, row by
 *  row. The same seed always gives the same picture. */
export function identiconCells(seed: string): IdenticonCell[] {
  let half = halfFrom(hash(seed));
  // Re-draw a pattern that would be almost empty or almost solid. Bounded,
  // and keyed on the seed, so it stays deterministic.
  for (let attempt = 1; attempt < 16; attempt++) {
    const lit = half.filter(Boolean).length * 2;
    if (lit >= MIN_LIT && lit <= MAX_LIT) break;
    half = halfFrom(hash(`${seed}#${attempt}`));
  }
  return mirrored(half).map((on, i) => ({ on, wave: Math.floor(i / GRID) + (i % GRID) }));
}

export interface AgentAppearance { seed: string; color: string }
/** Every agent color. Older agents without a saved color hash into this
 *  list, so its order must not change. */
export const AGENT_COLORS = ["#2dd4bf", "#f59e0b", "#a78bfa", "#f472b6", "#60a5fa", "#a3e635", "#fb7185", "#22d3ee"];
/** Colors given to new agents, in order of preference. Amber, rose and cyan
 *  are left out because they read as Needs you, Failed and Ready. */
export const NEW_AGENT_COLORS = ["#a78bfa", "#60a5fa", "#f472b6", "#2dd4bf", "#a3e635"];

/** Older agents keep their handle pattern, with a stable color everywhere. */
export function legacyAppearance(id: string): AgentAppearance {
  return { seed: id, color: AGENT_COLORS[hash(id) % AGENT_COLORS.length] };
}

/** Randomize once, then store the result with the agent. */
export function createAppearance(used: AgentAppearance[] = []): AgentAppearance {
  // The first unused color in order of preference; when all are used, any of them.
  const available = NEW_AGENT_COLORS.filter(color => !used.some(a => a.color === color));
  const bits = crypto.getRandomValues(new Uint32Array(1))[0];
  const color = available[0] ?? NEW_AGENT_COLORS[bits % NEW_AGENT_COLORS.length];
  const patterns = new Set(used.map(a => identiconCells(a.seed).map(c => +c.on).join("")));
  for (let attempt = 0; attempt < 256; attempt++) {
    const seed = crypto.randomUUID();
    if (!patterns.has(identiconCells(seed).map(c => +c.on).join(""))) return { seed, color };
  }
  return { seed: crypto.randomUUID(), color };
}

/** Random faces for the hover scramble: each mirrored left to right like a real avatar, never blank or solid. */
export function scrambleFrames(count: number, random: () => number = Math.random): boolean[][] {
  return Array.from({ length: count }, () => {
    const half = Array.from({ length: GRID * HALF }, () => random() < 0.5);
    if (half.every((on) => on === half[0])) half[0] = !half[0];
    return mirrored(half);
  });
}
