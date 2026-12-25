import type { RunnerLimitKind, RunnerSnapshot } from './types.ts';

export interface RunnerViewModel {
  id: string;
  kind: 'goal' | 'loop';
  phase: string;
  label: string;
  objective: string;
  metric: string;
  stateLabel: string;
  needsYou: boolean;
  limitHit: boolean;
  /** Which cap stopped the run, or null when it was not a cap. */
  limitKind: RunnerLimitKind | null;
  /** A cost or invocation cap: Resume cannot fix it, the number has to change. */
  hardLimit: boolean;
  /** Paused but resumable without touching limits. */
  canResume: boolean;
  /** Waiting on an approval or an answer; chat does not approve it by itself. */
  waiting: boolean;
  paused: boolean;
  running: boolean;
  nextRunAt?: number | null;
  countdown?: string;
  /** True only when the worker reported real criteria; never fabricated from usage. */
  hasChecklist: boolean;
  checklistDone: number;
  checklistTotal: number;
  isTerminal: boolean;
  isCheckIn: boolean;
}

function formatCountdown(nextRunAt: number | null | undefined, nowMs: number): string {
  if (nextRunAt == null) return '';
  const diff = Math.max(0, nextRunAt - nowMs);
  const totalSec = Math.floor(diff / 1000);
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

/** "at 10:42 PM", or "tomorrow at 9:00 AM": when a loop runs next. A loop is never more than a day apart. */
export function nextRunLabel(at: number): string {
  const when = new Date(at);
  const time = when.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  return when.toDateString() === new Date().toDateString() ? `at ${time}` : `tomorrow at ${time}`;
}

export function runnerView(snapshot: RunnerSnapshot | null, nowMs: number): RunnerViewModel | null {
  if (!snapshot || snapshot.dismissed) return null;
  const limitKind = snapshot.limitKind ?? null;
  const hardLimit = limitKind === 'cost' || limitKind === 'invocations' || (snapshot.reason === 'limit' && limitKind == null);
  const waiting = snapshot.phase === 'waiting';
  const isCheckIn = snapshot.phase === 'paused' && !hardLimit && (limitKind === 'check_in' || snapshot.reason === 'stuck');
  const needsYou = waiting || hardLimit || isCheckIn || ['approval','question','blocked','stuck','provider_error','provider_usage','configuration','storage'].includes(snapshot.reason);
  const limitHit = hardLimit || snapshot.reason === 'limit' || snapshot.reason === 'provider_usage';
  const obj = snapshot.objective ?? snapshot.prompt ?? '';
  const checklist = snapshot.checkpoint?.criteria;
  const hasChecklist = !!checklist && checklist.length > 0;
  const checklistDone = hasChecklist ? checklist!.filter(c => c.status === 'done').length : 0;
  const checklistTotal = hasChecklist ? checklist!.length : 0;
  let metric = '';
  if (snapshot.kind === 'goal' && hasChecklist) {
    metric = `✓ ${checklistDone}/${checklistTotal}`;
  } else if (snapshot.kind === 'loop') {
    if (snapshot.phase === 'running') metric = 'Running';
    else if (snapshot.phase === 'scheduled' && snapshot.nextRunAt) metric = `Next in ${formatCountdown(snapshot.nextRunAt, nowMs)}`;
    else metric = snapshot.limits.maxTurns == null
      ? `${snapshot.usage.turns} ${snapshot.usage.turns === 1 ? 'run' : 'runs'}`
      : `${snapshot.usage.turns}/${snapshot.limits.maxTurns} runs`;
  }

  let stateLabel: string = snapshot.phase;
  if (waiting) stateLabel = 'Waiting for you';
  else if (snapshot.phase === 'paused') stateLabel = limitHit ? 'Limit hit' : needsYou ? 'Waiting for you' : 'Paused';
  else if (snapshot.phase === 'running') stateLabel = 'Running';
  else if (snapshot.phase === 'scheduled') stateLabel = 'Scheduled';
  else if (snapshot.phase === 'completed') stateLabel = 'Finished';
  else if (snapshot.phase === 'ended') stateLabel = 'Ended';

  const isTerminal = snapshot.phase === 'completed' || snapshot.phase === 'ended';
  const canResume = snapshot.phase === 'paused' && !hardLimit;

  return {
    id: snapshot.id,
    kind: snapshot.kind,
    phase: snapshot.phase,
    label: stateLabel,
    objective: obj,
    metric: needsYou || limitHit || snapshot.phase === 'paused' || snapshot.phase === 'completed' || snapshot.phase === 'ended' ? stateLabel : metric,
    stateLabel,
    needsYou,
    limitHit,
    limitKind,
    hardLimit,
    canResume,
    waiting,
    paused: snapshot.phase === 'paused',
    running: snapshot.phase === 'running' || snapshot.phase === 'scheduled',
    nextRunAt: snapshot.nextRunAt ?? null,
    countdown: snapshot.nextRunAt ? formatCountdown(snapshot.nextRunAt, nowMs) : undefined,
    hasChecklist,
    checklistDone,
    checklistTotal,
    isTerminal,
    isCheckIn,
  };
}
