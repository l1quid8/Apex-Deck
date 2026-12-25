import type { Message } from '../types.ts';
import { hasMention } from '../recipients.ts';
import { mentionFor, type Mentionable } from '../slug.ts';
import { spokenEvery, type RunnerAnswer } from './ask.ts';
import { applyRunnerAnswer, applyRunnerReply } from './client.ts';
import { saidSince } from './notes.ts';
import { detectRunnerReply, type RunnerReply } from './reply.ts';
import type { RunnerSnapshot } from './types.ts';

type Transport = Parameters<typeof applyRunnerReply>[0];

/** What came of telling a run something: the run as it is now, and anything the person should hear. */
export interface RunnerOutcome { snapshot?: RunnerSnapshot | null; notice?: string; failed?: true }

/** Words said in a thread that also steer its goal or loop. They are still posted, like any message. */
export interface RunnerTalk {
  /** Who answers them: nobody when the run only has to read them on its next turn, its own agent, or null for whoever the thread picks. */
  to: string[] | null;
  /** Act before posting them, because stopping can't wait behind the work it stops. Anything else comes after, so the thread reads in order. */
  first: boolean;
  act(): Promise<RunnerOutcome>;
}

const VERB = { resume: 'continue', add: 'continue', pause: 'pause', end: 'end', interval: 'reschedule' } as const;

const carryOut = (run: RunnerSnapshot, action: keyof typeof VERB, apply: () => ReturnType<typeof applyRunnerReply>, after?: (now: RunnerSnapshot | null) => string | undefined) => async (): Promise<RunnerOutcome> => {
  try {
    const { snapshot, done } = await apply();
    return { snapshot, notice: done ? after?.(snapshot) : `This ${run.kind} had already moved on, so nothing changed.` };
  } catch (error) {
    return { notice: `Couldn't ${VERB[action]} this ${run.kind}: ${String(error).replace(/^Error: /, '')}`, failed: true };
  }
};

/** What the run's own line in the thread doesn't show by itself. */
const worthSaying = (run: RunnerSnapshot, reply: RunnerReply) => (now: RunnerSnapshot | null): string | undefined => {
  if (reply.action === 'pause' && reply.timed) return `This ${run.kind} stays paused until you say “keep going”.`;
  if (reply.action !== 'interval') return undefined;
  return now?.phase === 'paused' ? `Once it's going again, this loop will run ${spokenEvery(reply.seconds)}.` : `This loop now runs ${spokenEvery(reply.seconds)}.`;
};

/** The run's own agent, where another one could answer instead. */
const itsAgent = (run: RunnerSnapshot, people: readonly Mentionable[]) =>
  people.length > 1 && people.some((who) => who.id === run.workers[0]) ? [run.workers[0]] : null;

/** What a typed message does to this thread's run, the same on the desktop and the phone. Null for ordinary chat. */
export function runnerTalk(backend: Transport, room: string, run: RunnerSnapshot, text: string, { people, last, busy }: {
  people: readonly Mentionable[];
  /** The last thing said in the thread. */
  last?: Message | null;
  /** An agent is mid-reply. */
  busy?: boolean;
}): RunnerTalk | null {
  const workers = people.filter((who) => run.workers.includes(who.id)).flatMap((who) => [who.display_name, mentionFor(who)]);
  const reply = detectRunnerReply(text, run, { workers, since: saidSince(run, last, people), busy });
  if (!reply) return null;
  if (reply.action === 'none') return { to: [], first: false, act: async () => ({ notice: reply.problem }) };
  const stops = reply.action === 'pause' || reply.action === 'end';
  return {
    to: !(stops && reply.more) ? [] : hasMention(text, people) ? null : itsAgent(run, people),
    first: stops && run.phase !== 'paused',
    act: carryOut(run, reply.action, () => applyRunnerReply(backend, room, run, reply), worthSaying(run, reply)),
  };
}

const UNNAMED = /^(?:new chat|group chat|new thread|new work thread)?$/i;
const LONGEST_NAME = 48;

/**
 * What to call a thread that a goal or loop starts, or null when it has a name. The host names a
 * thread after the first thing you say in it, which here would be an answer like "Keep going".
 */
export function runThreadName(title: string, objective: string): string | null {
  if (!UNNAMED.test(title.trim())) return null;
  const words = objective.trim().split('\n')[0].replace(/\s+/g, ' ');
  if (words.length <= LONGEST_NAME) return words || null;
  return `${words.slice(0, LONGEST_NAME).replace(/\s+\S*$/, '')}…`;
}

/** The same for an answer picked with a button. A run that stops still owes its summary, so its agent answers. */
export function runnerAnswerTalk(backend: Transport, room: string, run: RunnerSnapshot, answer: RunnerAnswer, people: readonly Mentionable[]): RunnerTalk {
  return {
    to: answer.action === 'end' ? itsAgent(run, people) : [],
    first: false,
    act: carryOut(run, answer.action, () => applyRunnerAnswer(backend, room, run, answer.action)),
  };
}
