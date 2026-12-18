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

const MAX_TRANSFORM_LAND_MS = Math.ceil(
  Math.max(...TRANSFORM_MOVES.map((move) => move.duration[1])) * LANDING_OFFSET_RATIO,
);
const MIN_REGULAR_BUDGET_MS = 750;
const SOFT_TRANSFORM_LEAD_MS = 920;
const LANDING_MIN_GUARD_MS = 40;
const LANDING_MAX_GUARD_MS = 80;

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

const TIER_WEIGHTS: ReadonlyArray<readonly [CompanionTier, number]> = [
  ["relaxed", 60],
  ["playful", 25],
  ["surprise", 15],
];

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

  /** Pick a phrase not present in the last 8 phrases. */
  nextPhrase(): string {
    const fresh = COMPANION_PHRASES.filter((phrase) => !this.recentPhrases.includes(phrase));
    const phrase = pick(this.rng, fresh.length > 0 ? fresh : COMPANION_PHRASES);
    this.recentPhrases.push(phrase);
    if (this.recentPhrases.length > PHRASE_MEMORY) this.recentPhrases.shift();
    return phrase;
  }

  /** Whether the most recent play belonged to the surprise tier. */
  wasLastSurprise(): boolean {
    return this.lastTier === "surprise";
  }

  /** Draw the next regular move honoring tier mix, non-repetition, and optional max duration budget. */
  nextPlay(relaxedOnly = false, maxDuration?: number): Play {
    const tiers: CompanionTier[] = relaxedOnly ? ["relaxed"] : ["relaxed", "playful", "surprise"];
    const allowed = COMPANION_MOVES.filter((move) => {
      if (!tiers.includes(move.tier)) return false;
      if (move.id === this.lastMoveId) return false;
      if (move.tier === "surprise" && this.lastTier === "surprise") return false;
      if (maxDuration !== undefined && move.duration[0] > maxDuration) return false;
      return true;
    });
    const move = this.chooseByTier(allowed, tiers, maxDuration);
    return this.materialize(move, maxDuration);
  }

  /** Draw a timeline-aligned transformation jump (never repeating the previous move or chaining surprises). */
  nextTransformPlay(): Play {
    const candidates = TRANSFORM_MOVES.filter((move) => {
      if (move.id === this.lastMoveId) return false;
      if (move.tier === "surprise" && this.lastTier === "surprise") return false;
      return true;
    });
    const fallback = TRANSFORM_MOVES.filter((move) => !(move.tier === "surprise" && this.lastTier === "surprise"));
    const pool = candidates.length > 0 ? candidates : fallback.length > 0 ? fallback : TRANSFORM_MOVES;
    const move = pick(this.rng, pool);
    return this.materialize(move);
  }

  private materialize(move: CompanionMove, maxDuration?: number): Play {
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

  /** Weight selection by tier share rather than raw move count per tier. */
  private chooseByTier(moves: readonly CompanionMove[], tiers: readonly CompanionTier[], maxDuration?: number): CompanionMove {
    const fallback = COMPANION_MOVES.filter((move) => tiers.includes(move.tier) && (maxDuration === undefined || move.duration[0] <= maxDuration));
    const pool = moves.length > 0 ? moves : fallback.length > 0 ? fallback : COMPANION_MOVES.filter((move) => tiers.includes(move.tier));
    const countInTier = (tier: CompanionTier) => pool.filter((move) => move.tier === tier).length || 1;
    const shareOf = (tier: CompanionTier) => (TIER_WEIGHTS.find(([name]) => name === tier)?.[1] ?? 1) / countInTier(tier);
    const total = pool.reduce((sum, move) => sum + shareOf(move.tier), 0);
    let roll = this.rng() * total;
    for (const move of pool) {
      roll -= shareOf(move.tier);
      if (roll <= 0) return move;
    }
    return pool[pool.length - 1];
  }

  /** Rest duration: 35% quick (100–280ms), 45% normal (350–700ms), 20% long (800–1,300ms); never two long rests in a row. */
  nextRest(): number {
    const roll = this.rng();
    let bucket = roll < 0.35 ? 0 : roll < 0.8 ? 1 : 2;
    if (bucket === 2 && this.lastRestLong) bucket = 1;
    this.lastRestLong = bucket === 2;
    if (bucket === 0) return Math.round(between(this.rng, 100, 280));
    if (bucket === 1) return Math.round(between(this.rng, 350, 700));
    return Math.round(between(this.rng, 800, 1300));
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
 * phrase landings fall strictly inside [5,000ms, 8,000ms] without ever
 * interrupting an in-flight move.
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

  const hardMoveEnd = maxLandingAt - MAX_TRANSFORM_LAND_MS;
  const softMoveEnd = goal - SOFT_TRANSFORM_LEAD_MS;
  const moveDeadline = Math.min(softMoveEnd, hardMoveEnd);

  let rest = immediate ? 0 : director.nextRest();
  let room = Math.floor(moveDeadline - (now + rest));
  if (!immediate && room < MIN_REGULAR_BUDGET_MS && Math.floor(moveDeadline - (now + 220)) >= MIN_REGULAR_BUDGET_MS) {
    rest = Math.min(rest, 220);
    room = Math.floor(moveDeadline - (now + rest));
  }

  if (room >= MIN_REGULAR_BUDGET_MS) {
    const startAt = now + rest;
    const maxDuration = Math.floor(Math.min(goal - 685, hardMoveEnd) - startAt);
    return {
      kind: "move",
      restMs: rest,
      play: director.nextPlay(false, maxDuration),
    };
  }

  const play = director.nextTransformPlay();
  const landOffset = Math.round(play.duration * LANDING_OFFSET_RATIO);
  const minLaunchAt = minLandingAt - landOffset;
  const maxLaunchAt = maxLandingAt - landOffset;
  const launchAt = Math.max(minLaunchAt, Math.min(goal - landOffset, maxLaunchAt));
  return {
    kind: "transform",
    restMs: Math.max(0, Math.round(launchAt - now)),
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
