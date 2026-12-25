import { moreRoom, runnerAsk, spokenEvery } from './ask.ts';
import type { RunnerSnapshot } from './types.ts';
import { runnerView } from './viewModel.ts';

/**
 * A chat message that is also an instruction to this thread's goal or loop: "keep going",
 * "pause", "every 30 minutes", "stop here and summarize". `none` was understood but can't be done.
 *
 * The words always go into the thread. Nobody is asked to answer them unless `more` is set: a run
 * that keeps going reads them on its next turn, and one that stopped has nothing left to say.
 */
export type RunnerReply =
  | { action: 'resume' }
  /** `more`: the message says or asks something else too, which is for the agent to answer. */
  | { action: 'pause' | 'end'; more?: true }
  | { action: 'interval'; seconds: number }
  | { action: 'none'; problem: string };

export interface RunnerReplyContext {
  /** What the run's own agents answer to, without the @. A message naming anyone else is not for the run. */
  workers?: readonly string[];
  /** Deck's own question about the run is the last thing said, so a bare "yes" or "no" answers it. */
  asked?: boolean;
  /** An agent is mid-reply. */
  busy?: boolean;
}

/** Longer than this is ordinary chat, however it starts. */
const MAX_LENGTH = 300;
const MIN_INTERVAL_S = 10;
const MAX_INTERVAL_S = 86_400;

/** Words around an instruction that don't change it: "ok, can you keep going please". */
const LEAD = /^(?:(?:ok(?:ay)?|yes|yeah|yep|yup|sure|great|good|nice|perfect|cool|thanks|thank you|alright|all right|actually|hey|hi|please|pls|just|now|so|and|then|let's|lets|go ahead and|(?:i think )?(?:you|we) (?:can|should)|i(?: want|'d like) you to|(?:can|could|would|will) you)\b[,.!:;]*|(?:no|nope|nah)(?:[,.!:;]+|(?= (?:keep|carry|continue)\b)))\s*/;
const TAIL = /[\s,]+(?:please|pls|thanks|thank you|thx|for me|then|ok(?:ay)?)$/;

const THE = '(?:the|this|that|your|my|our)';
const IT = `(?: (?:it|this|that|(?:${THE} )?(?:goal|loop|run)))?`;
const COUNTS: Record<string, number> = { a: 1, an: 1, one: 1, two: 2, three: 3, four: 4, five: 5, six: 6, eight: 8, ten: 10, twelve: 12, fifteen: 15, twenty: 20, thirty: 30, 'forty five': 45, 'forty-five': 45, sixty: 60 };
const UNITS: Record<string, number> = { s: 1, m: 60, h: 3600, d: 86_400, w: 604_800 };
const AMOUNT = `(\\d{1,5}|${Object.keys(COUNTS).join('|')})[ -]?(s|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?|d|days?|w|weeks?)`;
const FOR_NOW = `(?: (?:here|there|now|right (?:here|there|now)|(?:for )?a (?:bit|sec|second|minute|moment|while)|for (?:now|today|tonight|the (?:night|day|weekend)|${AMOUNT})|until (?:tomorrow|later|tonight|i'm back|i get back|i say so)))?`;
const SUM_UP = '(?:summari[sz]e|sum (?:it |this |things )?up|wrap (?:it |this |things )?up|(?:give|send|write) me a summary|tell me where (?:we|you|things) (?:are|stand|got to))\\b';
/** More words after the instruction, for the agent: "keep going, but skip the deploy". */
const MORE = '[,.!;:] .+';
const match = (...parts: string[]) => new RegExp(`^(?:${parts.join('|')})$`);

const KEEP = 'keep (?:going|working|trying|running|checking|at it)|continue(?: (?:going|working|running|checking))?|resume|unpause|carry on';
const RESUME = match(
  `(?:${KEEP})(?: (?:on|with))?${IT}(?: now)?`,
  `keep (?:it|this|${THE} (?:goal|loop|run)) (?:going|running)`,
  "pick (?:it |this )?(?:back )?up(?: where you left off)?|(?:get )?back to (?:it|work)|(?:don'?t|do not) stop",
);
/** "Continue, but only once CI is green" is not "now". */
const LATER = '(?:(?:but|and|then) )?(?:only |just )?(?:tomorrow|later|tonight|after|once|when|if|unless|as soon as|before|not (?:yet|now|until))\\b';
const RESUME_MORE = match(`(?:${KEEP})(?:[,.!;:] (?!${LATER}).+|,? (?!${LATER})(?:but|and|until|till|then|without|this time) .+)`);
/** Asking for more money or calls, which only the button that names the amount can give. */
const RESUME_WITH = match(`(?:${KEEP})(?: (?:on|with|for))* (?:another|an extra) \\$?\\d[\\d.,]*(?: (?:dollars?|bucks|calls|model calls))?`);
const PAUSED = `(?:pause|stop|halt|hold off)(?: (?:working|running|checking|looping))?(?: on)?${IT}${FOR_NOW}`;
const PAUSE = match(PAUSED);
const PAUSE_MORE = match(`${PAUSED} and ${SUM_UP}.*`, `(?:pause|stop|halt)${IT}${MORE}`);
/** These only mean the run while it is the one working. */
const HOLD_ON = match(`(?:wait|hold on|hold up|hold it|hang on)${FOR_NOW}`);
const ITS_NAME = `(?:${THE} )?(?:goal|loop)`;
const ENDED = `(?:end|cancel|kill|drop|scrap|abandon|quit|delete|remove) ${ITS_NAME}(?: (?:now|here))?`;
const END_NAMED_MORE = match(`${ENDED}(?:${MORE}| and .+)`);
const END_NAMED = match(
  ENDED,
  `stop ${ITS_NAME} (?:for good|completely|permanently)`,
  `(?:i'm|i am|we're|we are) done with ${ITS_NAME}`,
);
const END_AND_SUM_UP = match(`(?:stop|end|finish)(?: (?:it|this|here|there|now|${ITS_NAME}))* and ${SUM_UP}.*`);
const END_IT = match('end (?:it|this)(?: (?:here|now))?', 'wrap (?:it |this |things )?up(?: (?:here|now))?');
/** Answers to Deck's question about the run, and to nothing else. */
const YES = match('y|yes|yeah|yep|yup|sure|ok|okay|go|go ahead|go on|go for it|do it|please do|proceed|absolutely|definitely|of course|sounds good');
const STOP_IT = `(?:stop|cancel|end)(?: (?:it|this))?(?: (?:here|there|now))?`;
const NO = match(`n|no|nope|nah|no thanks|no thank you|(?:that's |that is )?enough|that'll do|${STOP_IT}|(?:i'm|we're|we are) (?:done|good)(?: here)?|leave it(?: (?:there|here))?|call it(?: (?:a day|quits|here|done))?`);
const STOP = match(STOP_IT);

const LOOSE = '(?: (?:instead|from now on|from here on|going forward|now|at most))*';
const CHANGE = '(?:change|set|switch|move|make|update|adjust|slow|speed|bump|drop|go|run|check|do|have)(?: (?:it|this|that|the loop|this loop|the schedule|the interval|again|in|back|down|up|over|run|check))*(?: to)? (?:only |just )?';
const CADENCE = `(?:every (?:${AMOUNT}|(second|minute|hour|day|week)|(half (?:an )?hour))|(hourly|daily|weekly)|once (?:an|a|every) (hour|day|week))`;
const EVERY = new RegExp(`^(?:${CHANGE}${CADENCE}${LOOSE}(?:${MORE})?)$`);
const EVERY_ALONE = new RegExp(`^(?:only |just )?${CADENCE}${LOOSE}$`);
const SET_SCHEDULE = new RegExp(`^(?:change|set|switch|move|make|update|adjust) (?:the|this) (?:loop|schedule|interval|cadence|timing)(?: to)? (?:every )?${AMOUNT}${LOOSE}(?:${MORE})?$`);
const NAMED_CADENCE: Record<string, number> = { second: 1, minute: 60, hour: 3600, day: 86_400, week: 604_800, hourly: 3600, daily: 86_400, weekly: 604_800 };

const amount = (count: string, unit: string) => (COUNTS[count] ?? Number(count)) * UNITS[unit[0]];

/** The cadence a message asks for, in seconds and never clamped: a request out of range is told so. */
function cadenceOf(said: string): number | null {
  const set = SET_SCHEDULE.exec(said);
  if (set) return amount(set[1], set[2]);
  const every = EVERY_ALONE.exec(said) ?? EVERY.exec(said);
  if (!every) return null;
  const [, count, unit, word, half, adverb, once] = every;
  if (count && unit) return amount(count, unit);
  return half ? 1800 : NAMED_CADENCE[word ?? adverb ?? once] ?? null;
}

const THUMBS_UP = /^(?:[👍👌✅]\p{Emoji_Modifier}?\s*)+$/u;
const HANDLE = /@([\p{L}\p{N}_.-]*[\p{L}\p{N}_-])[,:]?/gu;

/** The message without politeness and the run's own names, or null when it can't be an instruction. */
function plain(text: string, workers: readonly string[]): string | null {
  const line = text.trim();
  if (!line || line.length > MAX_LENGTH || line.includes('\n')) return null;
  if (THUMBS_UP.test(line)) return 'yes';
  let said = line.toLowerCase().replace(/[‘’]/g, "'").replace(/[\p{Extended_Pictographic}\p{Emoji_Modifier}\u{fe0f}]/gu, ' ').replace(/\s+/g, ' ').trim();
  const names = workers.map((name) => name.toLowerCase()).filter(Boolean);
  for (const [, name] of said.matchAll(HANDLE)) if (name !== 'all' && name !== 'everyone' && !names.includes(name)) return null;
  said = said.replace(HANDLE, ' ').replace(/\s+/g, ' ').trim();
  // A question asks. Only "can you …?" also tells.
  if (said.includes('?') && !/^(?:(?:ok(?:ay)?|hey|please)[, ]+)?(?:can|could|would|will) you\b/.test(said)) return null;
  const trim = () => { said = said.replace(/^[\s,.!:;]+|[\s,.!?;:…]+$/g, ''); };
  trim();
  for (const name of names) {
    if (said.startsWith(`${name} `) || said.startsWith(`${name},`)) said = said.slice(name.length);
    else if (said.endsWith(` ${name}`)) said = said.slice(0, -name.length);
    trim();
  }
  while (TAIL.test(said)) { said = said.replace(TAIL, ''); trim(); }
  return said || null;
}

/**
 * Read a chat message as an instruction to the run in this thread, or null for ordinary chat.
 *
 * It has to open with words that can't mean much else, so "keep going, but skip the footer" counts
 * and "how do we keep going from here?" doesn't. Nothing here approves or answers a pending request: a run waiting on one only ends, by name.
 */
export function detectRunnerReply(text: string, snapshot: RunnerSnapshot | null, context: RunnerReplyContext = {}): RunnerReply | null {
  const view = runnerView(snapshot, Date.now());
  if (!snapshot || !view || view.isTerminal) return null;
  const full = plain(text, context.workers ?? []);
  if (!full) return null;
  let said = full;
  for (let lead = LEAD.exec(said); lead && lead[0].length < said.length; lead = LEAD.exec(said)) said = said.slice(lead[0].length);
  // "End the loop" is not about a goal.
  const named = new RegExp(`\\b${THE} (goal|loop)\\b`).exec(said)?.[1];
  if (named && named !== snapshot.kind) return null;

  if (END_NAMED.test(said)) return { action: 'end' };
  if (END_NAMED_MORE.test(said)) return { action: 'end', more: true };
  if (view.waiting) return null;

  if (snapshot.kind === 'loop') {
    const seconds = cadenceOf(said);
    if (seconds !== null) {
      if (seconds >= MIN_INTERVAL_S && seconds <= MAX_INTERVAL_S) return { action: 'interval', seconds };
      const now = snapshot.intervalSeconds ? ` This one still runs ${spokenEvery(snapshot.intervalSeconds)}.` : '';
      return { action: 'none', problem: `A loop can run from every 10 seconds to every 24 hours.${now}` };
    }
  }

  if (END_AND_SUM_UP.test(said)) return { action: 'end', more: true };

  if (view.paused) {
    const asking = !!runnerAsk(snapshot);
    // A blocked run asks something of its own, so a bare yes or no there is for the agent.
    const answers = asking && !!context.asked && !(snapshot.reason === 'blocked' && snapshot.checkpoint?.blocker);
    const yes = answers && (YES.test(said) || YES.test(full));
    if (!view.canResume && (yes || RESUME_WITH.test(said) || RESUME.test(said) || RESUME_MORE.test(said))) {
      const more = moreRoom(snapshot);
      return { action: 'none', problem: more ? `This ${snapshot.kind} used up its limit. Press “Keep going with another ${more.amount}” to give it more.`
        : `This ${snapshot.kind} used up its limit and can't be given more. End it and start again.` };
    }
    if (yes || RESUME.test(said) || RESUME_MORE.test(said)) return { action: 'resume' };
    if (answers && (NO.test(said) || NO.test(full))) return { action: 'end' };
    return asking && !context.busy && (END_IT.test(said) || (view.isCheckIn && STOP.test(said))) ? { action: 'end' } : null;
  }

  if (END_IT.test(said) && snapshot.phase === 'running') return { action: 'end' };
  // Between its runs a loop isn't working, so "stop" said to a busy agent is about that reply.
  if (snapshot.phase === 'running' || named || !context.busy) {
    if (PAUSE.test(said)) return { action: 'pause' };
    if (PAUSE_MORE.test(said)) return { action: 'pause', more: true };
  }
  return HOLD_ON.test(said) && snapshot.phase === 'running' ? { action: 'pause' } : null;
}

/** Whether the run can still take this instruction, asked again when it moved on in the meantime. */
export function replyStillFits(reply: RunnerReply, snapshot: RunnerSnapshot): boolean {
  const view = runnerView(snapshot, Date.now());
  if (!view || view.isTerminal) return false;
  switch (reply.action) {
    case 'resume': return view.canResume;
    case 'pause': return snapshot.phase === 'running' || snapshot.phase === 'scheduled';
    case 'interval': return snapshot.kind === 'loop';
    case 'end': return true;
    case 'none': return false;
  }
}
