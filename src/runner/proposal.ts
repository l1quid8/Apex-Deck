import type { RunnerKind } from './types.ts';
import { formatInterval } from './types.ts';

/** A natural-language request to start a goal or loop. Offered inline, never auto-started. */
export interface RunnerProposal {
  kind: RunnerKind;
  label: string;
  /** Loops only: exact cadence in seconds, already clamped to the supported range. */
  intervalSeconds?: number;
}

export interface DetectRunnerProposalOptions {
  /** An armed or running runner already owns the composer, so stay quiet. */
  hasActiveRunner?: boolean;
}

const MIN_INTERVAL_S = 10;
const MAX_INTERVAL_S = 86_400;
const DEFAULT_LOOP_INTERVAL_S = 600;

/** Wording that means "keep going until done" rather than "do this once". */
const STRONG_GOAL =
  /\b(?:keep working|keep going|keep at it|until|don'?t stop|do not stop|non-?stop|till|work until|keeps? (?:working|going)|(?:and|then) stop)\b/i;

/** A bare mention of the word is weaker, so a question can still fall through. */
const GOAL_MARKERS = new RegExp(`${STRONG_GOAL.source}|\\bgoal\\b`, 'i');

/** Wording that means "do this again and again". */
const LOOP_MARKERS = /\b(?:loop|recurring|repeatedly|over and over|again and again|on a schedule|schedule)\b/i;

const UNIT_SECONDS: Record<string, number> = {
  s: 1, sec: 1, secs: 1, second: 1, seconds: 1,
  m: 60, min: 60, mins: 60, minute: 60, minutes: 60,
  h: 3600, hr: 3600, hrs: 3600, hour: 3600, hours: 3600,
  d: 86_400, day: 86_400, days: 86_400,
};

/** "every 10 minutes", "every 90s", "hourly", "every hour", "each day". */
const CADENCE = new RegExp(
  [
    '(?:every|each)\\s+(\\d+)\\s*(' + Object.keys(UNIT_SECONDS).join('|') + ')\\b',
    '(?:every|each)\\s+(hour|day|morning|night|weekday|minute)\\b',
    '\\b(hourly|daily|nightly|weekly)\\b',
    '\\bonce an hour\\b',
  ].join('|'),
  'i',
);

const WORD_UNIT_SECONDS: Record<string, number> = {
  minute: 60,
  hour: 3600,
  morning: 86_400,
  night: 86_400,
  weekday: 86_400,
  hourly: 3600,
  daily: 86_400,
  nightly: 86_400,
  weekly: 86_400,
};

const PAST_REFERENCE =
  /\b(?:started|was started|ran|have been running|has been running|had running|already running|earlier|yesterday|last (?:night|week)|this morning)\b/i;

const QUESTION_START =
  /^(?:what|how|why|which|who|when|where|does|do|did|is|are|can|could|would|should|shall|will|any)\b/i;

/** "can you ..." asks but also requests, so it still counts as a request. */
const REQUEST_QUESTION = /^(?:can|could|would|will)\s+(?:you|we)\b/i;

/** "start a goal ...", "loop: ...", "begin a loop that ...". */
const EXPLICIT_GOAL = /^(?:goal\s*:|(?:start|begin)\s+(?:a\s+|an\s+)?goal\b)/i;
const EXPLICIT_LOOP = /^(?:loop\s*:|(?:start|begin)\s+(?:a\s+|an\s+)?loop\b)/i;

/** Bare "start"/"begin" only counts when the message names a goal, a loop or a cadence. */
const BARE_START = /^(?:start|begin)\b/i;

function parseCadence(text: string): number | null {
  const m = CADENCE.exec(text);
  if (!m) return null;
  const [whole, count, unit, word, adverb] = m;
  let seconds: number | null = null;
  if (count && unit) {
    const n = Number(count);
    if (Number.isFinite(n) && n > 0) seconds = n * UNIT_SECONDS[unit.toLowerCase()];
  } else if (word) {
    seconds = WORD_UNIT_SECONDS[word.toLowerCase()] ?? null;
  } else if (adverb) {
    seconds = WORD_UNIT_SECONDS[adverb.toLowerCase()] ?? null;
  } else if (/once an hour/i.test(whole)) {
    seconds = 3600;
  }
  if (seconds == null || !Number.isFinite(seconds)) return null;
  return Math.min(MAX_INTERVAL_S, Math.max(MIN_INTERVAL_S, Math.round(seconds)));
}

/** Drop the scaffolding words so the label reads like a task, not a command. */
function cleanLabel(raw: string): string {
  let s = raw.trim();
  s = s.replace(/^[/!]\s*/, '');
  s = s.replace(/^(?:please|hey|ok|okay|so|and|then)\b[,:]?\s*/i, '');
  s = s.replace(/^(?:start|begin)\s+(?:a\s+|an\s+)?(?:goal|loop)\s*(?:to|that|:)?\s*/i, '');
  s = s.replace(/^(?:a\s+|an\s+)?(?:goal|loop)\s*(?:to|that|:)?\s*/i, '');
  s = s.replace(/^to\s+/i, '');
  s = s.replace(/\s+/g, ' ').trim();
  s = s.replace(/[.,;:]+$/, '').trim();
  return s ? s.charAt(0).toUpperCase() + s.slice(1) : '';
}

/**
 * The task to hand over when a proposal is started: the message without "start a loop"
 * and without its cadence, which the schedule already carries. Longer messages stay as
 * written, so nothing the person typed is lost. Empty when no task has been named yet.
 */
export function proposalObjective(text: string, proposal: RunnerProposal): string {
  const raw = text.trim();
  if (raw.includes('\n')) return raw;
  if (proposal.kind === 'goal') return cleanLabel(raw);
  const task = cleanLabel(raw.replace(CADENCE, ' '));
  return /^(?:run|do it|do this|repeat)?$/i.test(task) ? '' : task;
}

/**
 * Decide whether a chat message is asking for a goal or a loop.
 * Returns null for ordinary chat, questions, past-tense references and anything too short.
 */
export function detectRunnerProposal(
  text: string,
  opts: DetectRunnerProposalOptions = {},
): RunnerProposal | null {
  if (opts.hasActiveRunner) return null;
  const raw = (text ?? '').trim();
  if (!raw) return null;
  // Multi-paragraph messages are usually ordinary chat, not a one-line request.
  const body = raw.split(/\n\s*\n/)[0].trim();
  if (!body) return null;
  const words = body.split(/\s+/).filter(Boolean);
  if (words.length < 2) return null;

  const explicitGoal = EXPLICIT_GOAL.test(body);
  const explicitLoop = EXPLICIT_LOOP.test(body);
  const goalMarker = GOAL_MARKERS.test(body);
  const loopMarker = LOOP_MARKERS.test(body);
  const cadence = parseCadence(body);
  // "start the server" is ordinary chat; "start a goal" is not.
  const explicit =
    explicitGoal || explicitLoop || (BARE_START.test(body) && (goalMarker || loopMarker || cadence != null));

  if (!explicit) {
    // "I started a loop yesterday to check CI" is history, not a new request.
    if (PAST_REFERENCE.test(body)) return null;
    // A question stays quiet unless it names a cadence or actually asks for one.
    // "why did it keep working until noon?" asks; "can you check CI every 10m?" requests.
    const asks = body.endsWith('?') || QUESTION_START.test(body);
    if (asks && cadence == null && !REQUEST_QUESTION.test(body)) return null;
  }

  // A concrete cadence beats goal wording, so "keep working on CI every 10m" stays a loop.
  let kind: RunnerKind | null = null;
  if (explicitLoop) kind = 'loop';
  else if (cadence != null && !explicitGoal) kind = 'loop';
  else if (explicitGoal) kind = 'goal';
  else if (loopMarker && explicit) kind = 'loop';
  else if (goalMarker) kind = 'goal';
  else if (cadence != null) kind = 'loop';
  else if (explicit) kind = 'goal';
  if (!kind) return null;

  if (kind === 'goal') {
    const label = cleanLabel(body);
    return { kind, label: label || 'Goal' };
  }

  const seconds = cadence ?? DEFAULT_LOOP_INTERVAL_S;
  const action = body.replace(CADENCE, ' ').replace(/\s+/g, ' ').trim();
  const base = cleanLabel(action) || cleanLabel(body);
  return {
    kind: 'loop',
    label: base ? `${base} every ${formatInterval(seconds)}` : `Every ${formatInterval(seconds)}`,
    intervalSeconds: seconds,
  };
}
