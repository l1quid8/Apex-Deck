/**
 * The rotating phrases beside a working particle. All randomness is injected, so
 * the rules are testable without a browser:
 * - Phrases never repeat within the last 8, and favor the thread's own words.
 * - A phrase stays for 5 to 8 seconds.
 */
export const PHRASE_MEMORY = 8;
export const PHRASE_MIN_MS = 5000;
export const PHRASE_MAX_MS = 8000;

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

const between = (rng: () => number, lo: number, hi: number) => lo + rng() * (hi - lo);
const pick = <T>(rng: () => number, list: readonly T[]): T => list[Math.min(list.length - 1, Math.floor(rng() * list.length))];

export class CompanionDirector {
  private readonly rng: () => number;
  private recentPhrases: string[] = [];

  constructor(rng: () => number) {
    this.rng = rng;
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

  /** How long the current phrase stays (5,000 to 8,000ms). */
  nextPhraseDelay(): number {
    return Math.round(between(this.rng, PHRASE_MIN_MS, PHRASE_MAX_MS));
  }
}

let companionRngCounter = 0;

/** Generate an independent per-instance PRNG so simultaneous agents never synchronize. */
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
