/**
 * Pure, deterministic scheduler & selection engine for the live activity companion.
 *
 * Keeps all randomness rules testable without a browser:
 * - Equal-weight shuffled bag of all 12 shapes (random start, exhaust before reshuffle,
 *   no bag-boundary repeat, no Apex preference).
 * - 24 Mixed phrases (random start, never repeat within the last 8).
 * - 16 moves over 60% relaxed / 25% playful / 15% surprise tiers (never repeat the
 *   previous move, never chain consecutive surprises, never >2 consecutive rotations
 *   in the same direction, lateral travel within ±2.5px).
 * - Rest distribution 35% quick / 45% normal / 20% long (never consecutive long rests).
 * - Midair transformation cadence randomized inside 5–8 seconds.
 */
import { COMPANION_SHAPE_IDS, type CompanionShapeId } from "./liveCompanionShapes.ts";
import { COMPANION_MOVES, TRANSFORM_MOVES, type CompanionMove, type CompanionTier } from "./liveCompanionMoves.ts";

export const PHRASE_MEMORY = 8;
export const TRANSFORM_MIN_MS = 5000;
export const TRANSFORM_MAX_MS = 8000;
export const MAX_LATERAL = 2.5;
export const LANDING_OFFSET_RATIO = 0.89;
export const QUICK_REST_MAX_MS = 280;
export const NORMAL_REST_MAX_MS = 700;
export const LONG_REST_MIN_MS = 800;
export const LONG_REST_MAX_MS = 1300;

const MIN_REST_MS = 100;
const MIN_TRANSFORM_LAND_MS = Math.floor(
  Math.min(...TRANSFORM_MOVES.map((move) => move.duration[0])) * LANDING_OFFSET_RATIO,
);
const MAX_TRANSFORM_LAND_MS = Math.ceil(
  Math.max(...TRANSFORM_MOVES.map((move) => move.duration[1])) * LANDING_OFFSET_RATIO,
);
const MIN_REGULAR_BUDGET_MS = 750;
const SOFT_TRANSFORM_LEAD_MS = 1150;
const LANDING_MIN_GUARD_MS = 40;
const LANDING_MAX_GUARD_MS = 80;
const TIER_BALANCE_GAIN = 0.85;

export const COMPANION_PHRASES: readonly string[] = [
  // Whimsical
  "Percolating…", "Noodling…", "Tinkering…", "Concocting…",
  "Marinating…", "Spelunking…", "Simmering…", "Rummaging…",
  // Conversational
  "Figuring it out…", "Thinking it through…", "Connecting the dots…", "Putting it together…",
  "Mulling it over…", "Taking a closer look…", "Working through it…", "Getting somewhere…",
  // Playful
  "Herding cats…", "Consulting the void…", "Summoning gremlins…", "Bribing the compiler…",
  "Wrestling a raccoon…", "Doing wizard stuff…", "Asking the universe…", "Questioning reality…",
];

// Match against visible work labels locally. Never interpolate a command, path,
// or assistant event into a decorative phrase or send it back to the model.
const ACTIVITY_PHRASES: [RegExp, readonly string[]][] = [
  [/\b(tests?|testing|pytest|vitest|jest)\b/i, ["Chasing edge cases…", "Tickling the tests…", "Looking for cracks…"]],
  [/\b(searching|search|looking up|finding|grep|rg)\b/i, ["Following the clues…", "Sifting for signals…", "Hunting for matches…"]],
  [/\b(reading|reviewing|inspecting|checking)\b/i, ["Reading between lines…", "Checking the fine print…", "Following the thread…"]],
  [/\b(editing|patching|updating|refactoring)\b/i, ["Fitting the pieces…", "Smoothing rough edges…", "Tuning the details…"]],
  [/\b(building|build|compiling|bundling)\b/i, ["Wrangling the build…", "Gathering the pieces…", "Bribing the compiler…"]],
];

const TARGET_TIER_SHARE: Record<CompanionTier, number> = {
  relaxed: 0.6,
  playful: 0.25,
  surprise: 0.15,
};

export interface Play {
  move: CompanionMove;
  duration: number;
  amplitude: number;
  /** 1 (CW/right) or -1 (CCW/left). */
  dir: 1 | -1;
  /** Signed sideways travel in px, strictly within ±MAX_LATERAL. */
  lateral: number;
}

const between = (rng: () => number, lo: number, hi: number) => lo + rng() * (hi - lo);
const pick = <T>(rng: () => number, list: readonly T[]): T => list[Math.min(list.length - 1, Math.floor(rng() * list.length))];

function shuffle<T>(rng: () => number, list: readonly T[]): T[] {
  const out = list.slice();
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

export class CompanionDirector {
  private readonly rng: () => number;
  private bag: CompanionShapeId[] = [];
  private lastShape: CompanionShapeId | null = null;
  private recentPhrases: string[] = [];
  private lastMoveId: string | null = null;
  private lastTier: CompanionTier | null = null;
  private turnRun = 0;
  private lastTurn: 1 | -1 = 1;
  private lastRestLong = false;
  private readonly tierCounts: Record<CompanionTier, number> = {
    relaxed: 0,
    playful: 0,
    surprise: 0,
  };

  constructor(rng: () => number) {
    this.rng = rng;
  }

  /** Pop the next shape from an exhausted Fisher-Yates bag with no seam repeats. */
  nextShape(): CompanionShapeId {
    if (this.bag.length === 0) {
      this.bag = shuffle(this.rng, COMPANION_SHAPE_IDS);
      if (this.bag.length > 1 && this.bag[0] === this.lastShape) {
        const swap = 1 + Math.floor(this.rng() * (this.bag.length - 1));
        [this.bag[0], this.bag[swap]] = [this.bag[swap], this.bag[0]];
      }
    }
    const shape = this.bag.shift() as CompanionShapeId;
    this.lastShape = shape;
    return shape;
  }

  /** Favor the thread's own words, especially ones matching the current step. */
  nextPhrase(phrases: readonly string[] = [], activity?: string | null): string {
    const fresh = (phrase: string) => !this.recentPhrases.includes(phrase);
    const topical = phrases.filter(fresh);
    let choices = topical;
    if (activity) {
      const label = activity.slice(0, 200);
      const words = new Set(label.toLowerCase().match(/\p{L}{4,}/gu));
      const matches = topical.filter(line => line.toLowerCase().match(/\p{L}{4,}/gu)?.some(word => words.has(word)));
      const local = ACTIVITY_PHRASES.find(([pattern]) => pattern.test(label))?.[1].filter(fresh);
      if (matches.length) choices = matches;
      else if (local?.length) choices = local;
    }
    // A partial batch can be shorter than the history window. Use the built-ins
    // until a topical phrase is eligible again instead of repeating it.
    const phrase = pick(this.rng, choices.length ? choices : COMPANION_PHRASES.filter(fresh));
    this.recentPhrases.push(phrase);
    if (this.recentPhrases.length > PHRASE_MEMORY) this.recentPhrases.shift();
    return phrase;
  }

  /** Whether the most recent play belonged to the surprise tier. */
  wasLastSurprise(): boolean {
    return this.lastTier === "surprise";
  }

  /** Whether the most recently scheduled rest was a long rest (>= 800ms). */
  wasLastRestLong(): boolean {
    return this.lastRestLong;
  }

  /** Record the actual scheduled rest after any deadline adjustments. */
  recordRest(restMs: number): void {
    this.lastRestLong = restMs > NORMAL_REST_MAX_MS;
  }

  /** Draw the next regular move honoring overall 60/25/15 tier balance, non-repetition, and optional max duration budget. */
  nextPlay(relaxedOnly = false, maxDuration?: number): Play {
    const tiers: CompanionTier[] = relaxedOnly ? ["relaxed"] : ["relaxed", "playful", "surprise"];
    const allowed = COMPANION_MOVES.filter((move) => {
      if (!tiers.includes(move.tier)) return false;
      if (move.id === this.lastMoveId) return false;
      if (move.tier === "surprise" && this.lastTier === "surprise") return false;
      if (maxDuration !== undefined && move.duration[0] > maxDuration) return false;
      return true;
    });
    const fallback = COMPANION_MOVES.filter(
      (move) => tiers.includes(move.tier) && (maxDuration === undefined || move.duration[0] <= maxDuration),
    );
    const pool = allowed.length > 0 ? allowed : fallback.length > 0 ? fallback : COMPANION_MOVES.filter((move) => tiers.includes(move.tier));
    const move = this.chooseFromPool(pool);
    return this.materialize(move, maxDuration, !relaxedOnly);
  }

  /** Draw a timeline-aligned transformation jump (weighted by tier balance, never repeating or chaining surprises). */
  nextTransformPlay(): Play {
    const candidates = TRANSFORM_MOVES.filter((move) => {
      if (move.id === this.lastMoveId) return false;
      if (move.tier === "surprise" && this.lastTier === "surprise") return false;
      return true;
    });
    const fallback = TRANSFORM_MOVES.filter((move) => !(move.tier === "surprise" && this.lastTier === "surprise"));
    const pool = candidates.length > 0 ? candidates : fallback.length > 0 ? fallback : TRANSFORM_MOVES;
    const move = this.chooseFromPool(pool);
    return this.materialize(move, undefined, true);
  }

  private materialize(move: CompanionMove, maxDuration?: number, trackTier = true): Play {
    let dir: 1 | -1;
    if (move.turns && this.turnRun >= 2) {
      dir = this.lastTurn === 1 ? -1 : 1;
    } else {
      dir = this.rng() < 0.5 ? -1 : 1;
    }
    if (move.turns) {
      if (dir === this.lastTurn) this.turnRun++;
      else this.turnRun = 1;
      this.lastTurn = dir;
    }
    this.lastMoveId = move.id;
    this.lastTier = move.tier;
    if (trackTier) this.tierCounts[move.tier]++;

    const maxLat = Math.min(move.lateral, MAX_LATERAL);
    const lateral = maxLat === 0 ? 0 : between(this.rng, maxLat * 0.45, maxLat) * dir;
    const hiDuration = maxDuration !== undefined ? Math.max(move.duration[0], Math.min(move.duration[1], maxDuration)) : move.duration[1];
    return {
      move,
      duration: Math.round(between(this.rng, move.duration[0], hiDuration)),
      amplitude: between(this.rng, move.amplitude[0], move.amplitude[1]),
      dir,
      lateral,
    };
  }

  /** Smooth deficit-aware tier weight so overall plays (regular + transforms) hold 60/25/15 without starving any tier. */
  private tierWeight(tier: CompanionTier): number {
    const target = TARGET_TIER_SHARE[tier];
    const total = this.tierCounts.relaxed + this.tierCounts.playful + this.tierCounts.surprise;
    const deficit = target * total - this.tierCounts[tier];
    const adjustment = Math.max(-4, Math.min(4, TIER_BALANCE_GAIN * deficit));
    return target * Math.exp(adjustment);
  }

  /** Weight selection by balanced tier share rather than raw move count per tier. */
  private chooseFromPool(pool: readonly CompanionMove[]): CompanionMove {
    const countInTier = (tier: CompanionTier) => pool.filter((move) => move.tier === tier).length || 1;
    const shareOf = (tier: CompanionTier) => this.tierWeight(tier) / countInTier(tier);
    const total = pool.reduce((sum, move) => sum + shareOf(move.tier), 0);
    let roll = this.rng() * total;
    for (const move of pool) {
      roll -= shareOf(move.tier);
      if (roll <= 0) return move;
    }
    return pool[pool.length - 1];
  }

  /** Draw a candidate rest without committing it (callers commit the final rest via `recordRest`). */
  sampleRest(): number {
    const roll = this.rng();
    let bucket: 0 | 1 | 2;
    if (this.lastRestLong) {
      // Preserve the 35:45 quick-to-normal ratio when a long rest is forbidden.
      bucket = roll < 0.35 / 0.8 ? 0 : 1;
    } else {
      // Exact stationary Markov weights for 35% quick / 45% normal / 20% long with no consecutive longs.
      bucket = roll < 0.328125 ? 0 : roll < 0.75 ? 1 : 2;
    }
    if (bucket === 0) return Math.round(between(this.rng, MIN_REST_MS, QUICK_REST_MAX_MS));
    if (bucket === 1) return Math.round(between(this.rng, 350, NORMAL_REST_MAX_MS));
    return Math.round(between(this.rng, LONG_REST_MIN_MS, LONG_REST_MAX_MS));
  }

  /** Rest duration: 35% quick (100–280ms), 45% normal (350–700ms), 20% long (800–1,300ms); never two long rests in a row. */
  nextRest(): number {
    const rest = this.sampleRest();
    this.recordRest(rest);
    return rest;
  }

  /** Delay until the next midair shape + phrase transformation (5,000–8,000ms). */
  nextTransformDelay(): number {
    return Math.round(between(this.rng, TRANSFORM_MIN_MS, TRANSFORM_MAX_MS));
  }
}

/** One scheduled action against the companion's successive landing deadline. */
export type ScheduledStep =
  | { kind: "move"; restMs: number; play: Play }
  | { kind: "transform"; restMs: number; play: Play; landOffset: number };

/**
 * Decide the next rest + move (or midair transformation jump) so successive
 * phrase landings fall strictly inside [5,000ms, 8,000ms] without interrupting
 * an in-flight move or scheduling consecutive long rests.
 */
export function planNextCompanionStep(
  director: CompanionDirector,
  now: number,
  lastLandingAt: number,
  targetLandingAt: number,
  immediate = false,
): ScheduledStep {
  const minLandingAt = lastLandingAt + TRANSFORM_MIN_MS + LANDING_MIN_GUARD_MS;
  const maxLandingAt = lastLandingAt + TRANSFORM_MAX_MS - LANDING_MAX_GUARD_MS;
  const goal = Math.max(minLandingAt, Math.min(targetLandingAt, maxLandingAt));

  // Leave enough room after any regular move for at least a minimum quick rest
  // plus the longest possible transformation landing before maxLandingAt.
  const hardMoveEnd = maxLandingAt - MAX_TRANSFORM_LAND_MS - MIN_REST_MS;
  // Never enter the transform branch so early that reaching minLandingAt forces a long rest (> 700ms).
  const minTransformNow = minLandingAt - MIN_TRANSFORM_LAND_MS - NORMAL_REST_MAX_MS;
  const softMoveEnd = goal - SOFT_TRANSFORM_LEAD_MS;
  const moveDeadline = Math.min(softMoveEnd, hardMoveEnd);

  const drawnRest = immediate ? 0 : director.sampleRest();
  const room = Math.floor(moveDeadline - (now + drawnRest));
  const hardRoom = Math.floor(hardMoveEnd - (now + drawnRest));

  if (now < minTransformNow || room >= MIN_REGULAR_BUDGET_MS) {
    let rest = drawnRest;
    let maxDuration = now < minTransformNow
      ? hardRoom
      : Math.floor(Math.min(goal - MIN_TRANSFORM_LAND_MS, hardMoveEnd) - (now + rest));
    if (!immediate && maxDuration < MIN_REGULAR_BUDGET_MS && hardMoveEnd - (now + MIN_REST_MS) >= MIN_REGULAR_BUDGET_MS) {
      rest = Math.min(rest, Math.max(MIN_REST_MS, Math.floor(hardMoveEnd - MIN_REGULAR_BUDGET_MS - now)));
      if (rest > NORMAL_REST_MAX_MS && rest < LONG_REST_MIN_MS) rest = NORMAL_REST_MAX_MS;
      maxDuration = Math.floor(hardMoveEnd - (now + rest));
    }
    director.recordRest(rest);
    return {
      kind: "move",
      restMs: rest,
      play: director.nextPlay(false, maxDuration),
    };
  }

  const play = director.nextTransformPlay();
  const landOffset = Math.round(play.duration * LANDING_OFFSET_RATIO);
  const minRequiredRest = Math.max(0, Math.ceil(minLandingAt - landOffset - now));
  const maxAllowedRest = Math.max(0, Math.floor(maxLandingAt - landOffset - now));
  const maxNonLongRest = Math.min(maxAllowedRest, NORMAL_REST_MAX_MS);
  let upperRest = director.wasLastRestLong() ? maxNonLongRest : Math.min(maxAllowedRest, LONG_REST_MAX_MS);
  if (upperRest > NORMAL_REST_MAX_MS && upperRest < LONG_REST_MIN_MS) {
    upperRest = NORMAL_REST_MAX_MS;
  }
  const lowerRest = Math.min(minRequiredRest, upperRest);
  let rest = Math.max(lowerRest, Math.min(drawnRest, upperRest));
  if (rest > NORMAL_REST_MAX_MS && rest < LONG_REST_MIN_MS) {
    rest = NORMAL_REST_MAX_MS;
  }
  director.recordRest(rest);
  return {
    kind: "transform",
    restMs: rest,
    play,
    landOffset,
  };
}

let companionRngCounter = 0;

/** Generate an independent per-instance PRNG so simultaneous companions never synchronize. */
export function createCompanionRng(): () => number {
  let seed = ((++companionRngCounter * 0x9e3779b9) ^ Date.now() ^ Math.floor(Math.random() * 0x100000000)) >>> 0;
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    const buf = new Uint32Array(1);
    globalThis.crypto.getRandomValues(buf);
    seed = (seed ^ buf[0]) >>> 0;
  }
  // Murmur3 32-bit finalizer so adjacent counter values avalanche cleanly.
  seed = Math.imul(seed ^ (seed >>> 16), 0x85ebca6b) >>> 0;
  seed = Math.imul(seed ^ (seed >>> 13), 0xc2b2ae35) >>> 0;
  seed = (seed ^ (seed >>> 16)) >>> 0;
  return seededRng(seed);
}

/** Deterministic PRNG (Mulberry32) for reproducible tests and fresh per-mount shuffles. */
export function seededRng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
