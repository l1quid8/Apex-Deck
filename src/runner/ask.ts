import { DEFAULT_LIMITS, formatInterval, type RunnerLimits, type RunnerSnapshot } from './types.ts';
import { runnerView } from './viewModel.ts';

/** `text` is the button, and also what the person is shown to have said when they press it. */
export interface RunnerAnswer { text: string; action: 'resume' | 'end' | 'add' }

/** A goal or loop that stopped by itself, put the way its agent would ask about it. */
export interface RunnerAsk {
  /** The state in a word or two, for the header. */
  state: string;
  /** The whole thing in a few words, for lists and notices. */
  short: string;
  said: string;
  question: string;
  answers: RunnerAnswer[];
}

const KEEP_GOING: RunnerAnswer = { text: 'Keep going', action: 'resume' };
const SUM_UP: RunnerAnswer = { text: 'Stop here and summarize', action: 'end' };
const MAX_COST_MICROS = 1_000_000_000;
const MAX_INVOCATIONS = 1000;

const dollars = (micros: number) => `$${(micros / 1e6).toFixed(2)}`;

/**
 * One more helping of the limit a run used up, or null when it can't be raised. The amount is
 * named on the button: spending more is always the person's own choice, never part of "keep going".
 */
export function moreRoom(snapshot: RunnerSnapshot): { limits: RunnerLimits; amount: string } | null {
  const { limits, usage, limitKind } = snapshot;
  if (limitKind === 'cost' && limits.maxCostMicros) {
    const from = Math.max(limits.maxCostMicros, usage.costMicros ?? 0);
    const to = Math.min(MAX_COST_MICROS, from + Math.min(limits.maxCostMicros, DEFAULT_LIMITS.maxCostMicros!));
    return to > from ? { limits: { ...limits, maxCostMicros: to }, amount: dollars(to - from) } : null;
  }
  if (limitKind === 'invocations' && limits.maxInvocations) {
    const from = Math.max(limits.maxInvocations, usage.invocations);
    const to = Math.min(MAX_INVOCATIONS, from + Math.min(limits.maxInvocations, DEFAULT_LIMITS.maxInvocations!));
    return to > from ? { limits: { ...limits, maxInvocations: to }, amount: `${to - from} calls` } : null;
  }
  return null;
}

/** "2 hours", "45 minutes", "7 days": time the way it is said, not counted. */
export function spokenTime(ms: number): string {
  if (ms < 45_000) return 'less than a minute';
  const minutes = Math.max(1, Math.round(ms / 60_000));
  if (minutes < 60) return minutes === 1 ? 'a minute' : `${minutes} minutes`;
  const hours = Math.round(minutes / 60);
  if (hours < 36) return hours === 1 ? 'an hour' : `${hours} hours`;
  return `${Math.round(hours / 24)} days`;
}

/** A thread has one run at a time. Said wherever a second one is asked for. */
export const oneAtATime = (kind: RunnerSnapshot['kind']) => `This thread already has a ${kind}. Say “end the ${kind}” first.`;

export const counted = (n: number, one: string) => `${n.toLocaleString('en-US')} ${one}${n === 1 ? '' : 's'}`;

/** "every 10 minutes", "every hour", "every 90 seconds": a loop's schedule the way it is said. */
export function spokenEvery(seconds: number): string {
  const [n, unit] = seconds % 3600 === 0 ? [seconds / 3600, 'hour'] : seconds % 60 === 0 ? [seconds / 60, 'minute'] : [seconds, 'second'];
  return n === 1 ? `every ${unit}` : `every ${counted(n, unit)}`;
}

/** The agent's own report, tidied to one short line. */
function own(text: string): string {
  const flat = text.replace(/\s+/g, ' ').trim();
  const cut = flat.length > 180 ? `${flat.slice(0, 180).replace(/\s+\S*$/, '')}…` : flat;
  return /[.!?…]$/.test(cut) ? cut : `${cut}.`;
}

/** What the run needs from you now, or null while it is working, waiting on a request, over, or paused by you. */
export function runnerAsk(snapshot: RunnerSnapshot | null): RunnerAsk | null {
  const view = runnerView(snapshot, Date.now());
  if (!snapshot || !view?.paused || snapshot.reason === 'human' || snapshot.reason === 'none') return null;
  const { kind, usage, limits, checkpoint } = snapshot;
  const next = checkpoint?.next.trim() ? ` Next up: ${own(checkpoint.next)}` : '';
  const progress = view.hasChecklist ? ` ${view.checklistDone} of ${view.checklistTotal} steps are done.`
    : checkpoint?.done.trim() ? ` So far: ${own(checkpoint.done)}` : '';
  const ask = (state: string, short: string, said: string, question: string, answers = [KEEP_GOING, SUM_UP]): RunnerAsk => ({ state, short, said, question, answers });

  if (view.hardLimit) {
    const more = moreRoom(snapshot);
    const [state, used] = view.limitKind === 'cost' ? ['Out of budget', `its ${dollars(limits.maxCostMicros ?? 0)} budget`]
      : view.limitKind === 'invocations' ? ['Out of calls', `its ${limits.maxInvocations ?? usage.invocations} model calls`] : ['Limit hit', 'its limit'];
    return ask(state, more ? `${state}. Keep going?` : state, `This ${kind} has used ${used}, so I stopped.${progress}${next}`,
      more ? `Should I keep going with another ${more.amount}?` : 'Want me to sum up where it got to?',
      more ? [{ text: `Keep going with another ${more.amount}`, action: 'add' }, SUM_UP] : [SUM_UP]);
  }
  switch (snapshot.reason) {
    case 'stuck':
      return ask('Stuck', 'Stuck. Keep trying?', `I think I'm going round in circles. My last few turns didn't move this forward.${checkpoint?.blocker ? ` What's in the way: ${own(checkpoint.blocker)}` : next}`, 'Should I keep trying?');
    case 'blocked':
      return checkpoint?.blocker
        ? ask('Blocked', 'Blocked. Needs your call', `I can't get past this on my own: ${own(checkpoint.blocker)}`, 'How do you want to handle it? Tell me here, then say “keep going”.')
        : ask('Checking in', 'Done? Not every step is proven', `I think this is finished, but I couldn't prove every step.${progress}`, 'Should I keep going?');
    case 'provider_usage':
      return ask('Usage limit', 'Usage limit hit. Try again?', 'I ran into a usage limit on my plan, so I stopped.', 'Should I try again?');
    case 'provider_error':
      return ask('Hit an error', 'Hit an error. Try again?', "My last turn didn't finish properly, so I stopped.", 'Should I try again?');
    case 'recovery':
      return ask('Paused', 'Pick it back up?', 'Deck restarted while I was working on this.', 'Should I pick it back up?');
    case 'configuration':
      return ask('Paused', 'The agents here changed. Keep going?', 'The agents in this thread changed, so I stopped. If you removed one I need, add it back first.', 'Should I keep going?');
    case 'storage':
      return ask('Paused', 'Could not save. Try again?', 'Deck couldn\'t save my progress, so I stopped.', 'Should I try again?');
    case 'approval':
    case 'question':
      return ask('Needs your answer', 'Needs your answer', 'I still need your answer on something before I can carry on.', 'Should I ask again?');
    default: {
      const time = spokenTime(usage.elapsedMs || Date.now() - snapshot.startedAt);
      return kind === 'goal'
        ? ask('Checking in', 'Keep going?', `I've been on this for ${time}${usage.turns ? `, ${counted(usage.turns, 'turn')} in,` : ''} and it isn't finished yet.${progress}${next}`, 'Should I keep going?')
        : ask('Checking in', 'Keep it going?', `This has been running for ${time}${usage.turns ? `, ${counted(usage.turns, 'run')} so far` : ''}.`, 'Should I keep it going?');
    }
  }
}

/** Where the run is, in a word or two, for its thread's header on the desktop and the phone. Null once it is over. */
export function runnerStatus(snapshot: RunnerSnapshot | null): { text: string; tone: 'active' | 'paused' | 'needs' } | null {
  const view = runnerView(snapshot, Date.now());
  if (!snapshot || !view || view.isTerminal) return null;
  if (view.needsYou) return { text: runnerAsk(snapshot)?.state ?? 'Needs you', tone: 'needs' };
  if (view.paused) return { text: 'Paused', tone: 'paused' };
  if (view.kind === 'loop' && snapshot.intervalSeconds) return { text: formatInterval(snapshot.intervalSeconds), tone: 'active' };
  return { text: view.hasChecklist ? `${view.checklistDone}/${view.checklistTotal}` : 'Working', tone: 'active' };
}
