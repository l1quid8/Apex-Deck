import type { Message } from '../types.ts';
import { counted, spokenEvery, spokenTime } from './ask.ts';
import type { RunnerKind, RunnerSnapshot } from './types.ts';

/**
 * Deck's own notes about a goal or loop, for the screen only. The host writes them into the thread
 * with run ids and call counts; the transcript, exports and what the agents read stay as written.
 */
export type RunnerNote =
  /** The person's own words, which started the run. */
  | { event: 'started'; kind: RunnerKind; words: string; every?: string }
  /** `line` is the news and `detail` the rest of its sentence; `more` is what a finished run has to show. */
  | { event: 'finished' | 'ended' | 'checked_in' | 'paused'; id: string; line: string; detail: string; more?: string };

/** The host writes its notes under this id. An agent of the thread that has it is just an agent. */
const NOTE_SPEAKER = 'apex-agent';

const OLD_START = /^(Goal|Loop) started: ([\s\S]+)\nWorking: [^\n]*\[Runner [^\]\s]+\]$/;
const GOAL_START = /^Goal started: ([\s\S]+)$/;
const LOOP_START = /^Loop started \(every (\d+)([smh])\): ([\s\S]+)$/;
const FINISHED = /^(Goal|Loop) finished · (\d+) (?:turns|runs) · (\d+) calls · ([^\n]*)\.\n([\s\S]*)\n([^\n]*) \[Runner (\S+) completed\]$/;
const ENDED = /^(Goal|Loop) ended\. (\d+) turns\/runs · \d+ calls\. [^\n]*\[Runner (\S+) ended\]$/;
const CHECKED_IN = /^Still working on the (?:goal|loop) after (\d+) (turns|runs|minutes) in[^\n]*\[Runner (\S+) checked in\]$/;
const PAUSED = /^Paused at the ([^\n]+?) guard after (\d+) (turns|runs)\.[^\n]*\[Runner (\S+) paused\]$/;

const SECONDS: Record<string, number> = { s: 1, m: 60, h: 3600 };
const after = (n: string, unit: string) => (Number(n) ? `after ${counted(Number(n), unit.replace(/s$/, ''))}` : '');
const unitOf = (name: string) => (name === 'Goal' ? 'turn' : 'run');

export function runnerNote(message: Pick<Message, 'speaker' | 'text'>, participants: readonly { id: string }[] = []): RunnerNote | null {
  const { speaker, text } = message;
  if (speaker.kind !== 'bot' || speaker.id !== NOTE_SPEAKER || participants.some((who) => who.id === NOTE_SPEAKER)) return null;
  let m = OLD_START.exec(text);
  if (m) return { event: 'started', kind: m[1] === 'Goal' ? 'goal' : 'loop', words: m[2] };
  if ((m = GOAL_START.exec(text))) return { event: 'started', kind: 'goal', words: m[1] };
  if ((m = LOOP_START.exec(text))) return { event: 'started', kind: 'loop', words: m[3], every: spokenEvery(Number(m[1]) * SECONDS[m[2]]) };
  if ((m = FINISHED.exec(text))) {
    const [, name, turns, calls, cost, done, caveat, id] = m;
    return { event: 'finished', id, line: `${name} finished`, detail: after(turns, unitOf(name)), more: [done.trim(), `${counted(Number(calls), 'model call')} · ${cost}. ${caveat}`].filter(Boolean).join('\n\n') };
  }
  if ((m = ENDED.exec(text))) return { event: 'ended', id: m[3], line: `${m[1]} ended`, detail: after(m[2], unitOf(m[1])) };
  if ((m = CHECKED_IN.exec(text))) return { event: 'checked_in', id: m[3], line: 'Checked in', detail: `after ${m[2] === 'minutes' ? spokenTime(Number(m[1]) * 60_000) : counted(Number(m[1]), m[2].slice(0, -1))}` };
  if ((m = PAUSED.exec(text))) return { event: 'paused', id: m[4], line: 'Paused', detail: [after(m[2], m[3]), `because the ${m[1]}${m[1].startsWith('$') ? ' budget' : ''} ran out`].filter(Boolean).join(' ') };
  return null;
}

/**
 * Whether Deck's question about this run is the last thing said, so a bare "yes" can only mean it.
 * A reply of the run's own counts unless it asks something itself.
 */
export function runnerAsked(snapshot: RunnerSnapshot | null, last: Pick<Message, 'speaker' | 'text' | 'seq'> | null | undefined, participants: readonly { id: string }[] = []): boolean {
  if (!snapshot || !last) return false;
  const note = runnerNote(last, participants);
  if (note) return note.event !== 'started' && note.id === snapshot.id;
  return !!snapshot.replySeqs?.includes(last.seq) && !last.text.includes('?');
}
